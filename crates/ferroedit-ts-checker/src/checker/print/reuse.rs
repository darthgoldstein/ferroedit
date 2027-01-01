//! The node builder's reuse of written type nodes (`tryReuseExistingTypeNode`), printed as
//! TypeScript's printer prints them.

use ferroedit_ts_syntax::chars::skip_trivia;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::scanner::{number_to_string, string_to_number};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::{concat, join, Builder, Printed, Shape, Checker};
use crate::checker::data::*;
use crate::checker::declared::utf16;
use crate::generated::flags::{modifier_flags as mf, object_flags as of, symbol_flags as sf, type_facts as facts, type_flags as tf};

impl<'p> Checker<'p> {
    /// The type a written node stands for, under the mapper of the signature being printed.
    fn reused_node_type(&mut self, node: Node, builder: &Builder) -> (TypeId, bool) {
        let t = self.get_type_from_type_node(node);
        if builder.mapper == 0 {
            return (t, false);
        }
        let mapped = self.instantiate_type(t, builder.mapper);
        (mapped, mapped != t)
    }

    /// `existingTypeNodeIsNotReferenceOrIsReferenceWithCompatibleTypeArgumentCount`: a generic
    /// name a comment writes with too few arguments has them filled in.
    fn has_enough_type_arguments(&mut self, node: Node, name: Node, builder: &Builder) -> bool {
        let t = self.reused_node_type(node, builder).0;
        if self.object_flags(t) & of::REFERENCE == 0 {
            return true;
        }
        let symbol = self.resolve_entity_name(name, sf::TYPE, true, false, Node::NONE);
        let target = self.object(t).target;
        if symbol == 0 || self.get_declared_type_of_symbol(symbol) != target {
            return true;
        }
        let Some(parameters) = self.object(target).local_type_parameters.clone() else {
            return true;
        };
        self.elements(node, F::TypeArguments).len() >= self.get_min_type_argument_count(&parameters)
    }

    /// The elements of a copied list, each on a new line where the source began one and the
    /// quick fix keeps lines.
    fn join_on_lines(&self, parts: Vec<Vec<u16>>, nodes: &[Node], separator: &str) -> Vec<u16> {
        if !self.keep_source_lines || parts.len() != nodes.len() {
            return join(parts, separator);
        }
        let delimiter = utf16(separator.trim_end());
        let mut text = Vec::new();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                text.extend_from_slice(&delimiter);
                let source = self.source(nodes[i]);
                let from = self.end(nodes[i - 1]) as usize;
                let to = skip_trivia(source, self.pos(nodes[i]) as usize).max(from);
                match source[from..to].iter().filter(|&&c| c == 10).count() {
                    0 => text.push(32),
                    lines => text.extend(std::iter::repeat_n(10u16, lines)),
                }
            }
            text.extend(part);
        }
        text
    }

    /// The line breaks the source has before each member of a type literal and before its
    /// closing brace.
    fn literal_breaks(&self, node: Node, members: &[Node]) -> Vec<usize> {
        let text = self.source(node);
        let lines = |from: usize, to: usize| text[from..to.max(from)].iter().filter(|&&c| c == 10).count();
        let mut previous = skip_trivia(text, self.pos(node) as usize) + 1;
        let mut breaks = Vec::new();
        for &member in members {
            breaks.push(lines(previous, skip_trivia(text, self.pos(member) as usize)));
            previous = self.end(member) as usize;
        }
        breaks.push(lines(previous, self.end(node) as usize - 1));
        breaks
    }

    /// `canReuseTypeNode`
    fn can_reuse_type_node(&mut self, node: Node, builder: &Builder) -> bool {
        if self.reused_node_type(node, builder).1 {
            return false;
        }
        match self.kind(node) {
            k::TYPE_REFERENCE => {
                if self.is_const_type_reference(node) {
                    return false;
                }
                let name = self.child(node, F::TypeName);
                let mut symbol = self.resolve_entity_name(name, sf::TYPE, true, true, Node::NONE);
                if symbol == 0 {
                    symbol = self.resolve_entity_name(name, sf::NAMESPACE, true, true, Node::NONE);
                }
                if symbol == 0 {
                    // A name that means nothing stands for itself (an unresolved symbol, which
                    // counts as a type alias).
                    return (self.node_flags(node) & ferroedit_ts_syntax::ast::flags::JSDOC == 0
                        || self.intended_type_from_js_doc_reference(node).is_none())
                        && self.has_identifier_text(name);
                }
                if self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 {
                    if builder.mapper != 0 {
                        let declared = self.get_declared_type_of_symbol(symbol);
                        if self.instantiate_type(declared, builder.mapper) != declared {
                            return false;
                        }
                    }
                    return true;
                }
                // A name a comment writes that stands for another type is not written back.
                if self.node_flags(node) & ferroedit_ts_syntax::ast::flags::JSDOC != 0 {
                    // (A name that resolves to nothing counts as a type alias.)
                    let resolved = self.resolve_entity_name(name, sf::TYPE, true, false, Node::NONE);
                    return self.has_enough_type_arguments(node, name, builder)
                        && self.intended_type_from_js_doc_reference(node).is_none()
                        && (resolved == self.unknown_symbol || resolved != 0 && self.symbol(resolved).flags & sf::TYPE != 0);
                }
                true
            }
            k::TYPE_OPERATOR if self.operator(node) == k::UNIQUE_KEYWORD => {
                builder.enclosing.is_some() && self.ancestors_include(node, builder.enclosing)
            }
            _ => true,
        }
    }

    fn ancestors_include(&self, mut node: Node, ancestor: Node) -> bool {
        while node.is_some() {
            if node == ancestor {
                return true;
            }
            node = self.parent(node);
        }
        false
    }

    /// `canReuseTypeNodeAnnotation`: whether the written annotation of a declaration says what its
    /// type is.
    fn annotation_matches(&mut self, declaration: Node, existing: Node, t: TypeId, builder: &Builder) -> bool {
        if builder.enclosing.is_none() {
            return false;
        }
        let mut annotated = self.get_type_from_type_node(existing);
        if annotated == self.intrinsics.error {
            return true;
        }
        let kind = self.kind(declaration);
        let optional_property = matches!(kind, k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION)
            && self.child(declaration, F::QuestionToken).is_some();
        let optional_parameter = kind == k::PARAMETER && self.has_effective_question_token(declaration);
        if annotated != t && (optional_property || optional_parameter) {
            // `?` adds `undefined` to what is written.
            let without = self.get_type_with_facts(t, facts::NE_UNDEFINED);
            if without == annotated {
                annotated = t;
            }
        }
        if annotated != t {
            return false;
        }
        if self.object_flags(t) & of::REFERENCE != 0 && self.kind(existing) == k::TYPE_REFERENCE {
            let name = self.child(existing, F::TypeName);
            let symbol = self.resolve_entity_name(name, sf::TYPE, true, false, Node::NONE);
            let target = self.object(t).target;
            if symbol != 0 && self.get_declared_type_of_symbol(symbol) == target {
                let parameters = self.object(target).type_parameters.clone().unwrap_or_else(crate::checker::data::empty_list);
                let needed = self.get_min_type_argument_count(&parameters);
                return self.elements(existing, F::TypeArguments).len() >= needed;
            }
        }
        true
    }

    /// The annotation of a declaration, reused if it can be, followed by `| undefined` if asked.
    pub(super) fn reuse_annotation(
        &mut self,
        declaration: Node,
        existing: Node,
        t: TypeId,
        add_undefined: bool,
        builder: &mut Builder,
    ) -> Option<Printed> {
        if !self.annotation_matches(declaration, existing, t, builder) {
            return None;
        }
        if !add_undefined {
            return self.try_reuse_type_node(existing, builder);
        }
        if self.can_add_undefined(existing) {
            if let Some(printed) = self.try_reuse_type_node(existing, builder) {
                let mut text = printed.union_member();
                text.extend(utf16(" | undefined"));
                return Some(Printed::of(Shape::Union, text));
            }
        }
        // `serializeExistingTypeNode`: a written node that cannot take `| undefined` as it
        // stands is one member of the union, or the type is written out.
        let written = self.get_type_from_type_node(existing);
        let types = if self.ty(written).flags & tf::UNION != 0 { self.types_of(written) } else { vec![written] };
        if !types.into_iter().any(|t| self.ty(t).flags & tf::UNDEFINED != 0) {
            if let Some(printed) = self.try_reuse_type_node(existing, builder) {
                let needed = printed.shape == Shape::Union;
                let mut text = printed.wrapped(needed);
                text.extend(utf16(" | undefined"));
                return Some(Printed::of(Shape::Union, text));
            }
        }
        Some(self.print_type(written, builder))
    }

    /// `canAddUndefined`
    fn can_add_undefined(&mut self, node: Node) -> bool {
        if !self.strict_null_checks() {
            return true;
        }
        match self.kind(node) {
            kind if ferroedit_ts_syntax::scanner::is_keyword(kind) => true,
            k::LITERAL_TYPE
            | k::FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
            | k::ARRAY_TYPE
            | k::TUPLE_TYPE
            | k::TYPE_LITERAL
            | k::TEMPLATE_LITERAL_TYPE
            | k::THIS_TYPE => true,
            k::PARENTHESIZED_TYPE => {
                let inner = self.type_node(node);
                self.can_add_undefined(inner)
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                self.elements(node, F::Types).into_iter().all(|t| self.can_add_undefined(t))
            }
            _ => false,
        }
    }

    /// `tryReuseExistingTypeNode`: the written node, or nothing when it cannot stand here.
    pub(super) fn try_reuse_type_node(&mut self, node: Node, builder: &mut Builder) -> Option<Printed> {
        if !self.can_reuse_type_node(node, builder) {
            return None;
        }
        let length = builder.length;
        let mut failed = false;
        let printed = self.reuse_type(node, builder, &mut failed);
        if failed {
            builder.length = length;
            return None;
        }
        builder.length += (self.end(node) - self.pos(node)) as usize;
        Some(printed)
    }

    fn is_imported_by_a_comment(&mut self, symbol: SymbolId) -> bool {
        let declarations = self.symbol(symbol).declarations.clone();
        !declarations.is_empty()
            && declarations.iter().all(|&declaration| {
                let mut node = declaration;
                while node.is_some() {
                    if self.kind(node) == k::JS_DOC_IMPORT_TAG {
                        return true;
                    }
                    node = self.parent(node);
                }
                false
            })
    }

    /// `isJSDocIndexSignature`
    fn is_js_doc_index_signature(&mut self, node: Node) -> bool {
        let name = self.child(node, F::TypeName);
        let arguments = self.elements(node, F::TypeArguments);
        self.kind(name) == k::IDENTIFIER
            && self.text_u16(name).to_vec() == utf16("Object")
            && arguments.len() == 2
            && matches!(self.kind(arguments[0]), k::STRING_KEYWORD | k::NUMBER_KEYWORD)
    }

    fn has_identifier_text(&mut self, name: Node) -> bool {
        let right = match self.kind(name) {
            k::QUALIFIED_NAME => self.child(name, F::Right),
            _ => name,
        };
        right.is_some() && !self.text_u16(right).is_empty()
    }

    /// Whether the name a written node starts with means the same where the type is printed.
    pub(super) fn entity_name_is_reusable(&mut self, name: Node, meaning: u32, builder: &Builder) -> bool {
        if builder.enclosing.is_none() {
            return true;
        }
        let mut leftmost = name;
        loop {
            match self.kind(leftmost) {
                k::QUALIFIED_NAME => leftmost = self.child(leftmost, F::Left),
                k::PROPERTY_ACCESS_EXPRESSION => leftmost = self.expression(leftmost),
                _ => break,
            }
        }
        if self.kind(leftmost) != k::IDENTIFIER {
            return true;
        }
        // `typeof a.b` looks `a` up as a value; a qualified type name looks it up as a namespace.
        let meaning = if leftmost != name && meaning != sf::VALUE | sf::EXPORT_VALUE { sf::NAMESPACE } else { meaning };
        let written = self.resolve_entity_name(leftmost, meaning, true, true, Node::NONE);
        // A parameter is in the scope a signature is written in.
        if written != 0 && self.is_parameter_symbol(written) {
            return true;
        }
        let here = self.resolve_entity_name(leftmost, meaning, true, true, builder.enclosing);
        if written != 0 && self.symbol(written).flags & sf::TYPE_PARAMETER != 0 {
            return true;
        }
        if here == self.unknown_symbol || (here == 0) != (written == 0) {
            return false;
        }
        if here != 0 && self.is_declared_inside_a_function(here) {
            return false;
        }
        // A name a comment imports is never visible to declarations (`hasVisibleDeclarations`).
        if here != 0 && self.symbol(here).flags & sf::ALIAS != 0 && self.is_imported_by_a_comment(here) {
            return false;
        }
        if here != 0 {
            self.track(here, meaning);
        }
        written == 0 || {
            // `getSymbolIfSameReference`: two names of one thing.
            let a = self.get_export_symbol_of_value_symbol_if_exported(here);
            let b = self.get_export_symbol_of_value_symbol_if_exported(written);
            let a = self.get_merged_symbol(a);
            let b = self.get_merged_symbol(b);
            let a = self.resolve_symbol(a);
            let b = self.resolve_symbol(b);
            self.get_merged_symbol(a) == self.get_merged_symbol(b)
        }
    }

    /// One type node, falling back to the type it stands for when a name in it cannot be kept.
    fn reuse_type(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Printed {
        match self.reuse_type_worker(node, builder, failed) {
            Some(mut printed) => {
                printed.text = self.marked(node, printed.text, builder);
                printed
            }
            None => {
                let (t, _) = self.reused_node_type(node, builder);
                self.print_type(t, builder)
            }
        }
    }

    /// `word` for the token a field holds, noted like any copied node, or nothing.
    fn marked_token(&self, node: Node, field: F, word: &str, builder: &Builder) -> Vec<u16> {
        let token = self.child(node, field);
        if token.is_none() {
            return Vec::new();
        }
        self.marked(token, utf16(word), builder)
    }

    /// The text of a copied node between where it stood and where it ended, when a declaration
    /// map is to say so. A node of another file has no place in this one's map.
    pub(super) fn marked(&self, node: Node, text: Vec<u16>, builder: &Builder) -> Vec<u16> {
        if !builder.mark || self.declaring != Some(node.file) || node.is_none() {
            return text;
        }
        let mut out = place_mark(skip_trivia(self.source(node), self.pos(node) as usize));
        out.extend(text);
        out.extend(place_mark(self.end(node) as usize));
        out
    }

    /// `tryVisitSimpleTypeNode`: a reference that cannot be kept fails the `keyof` or indexed
    /// access around it, which is then printed from its type as a whole.
    fn reuse_simple_type(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Option<Printed> {
        let mut inner = node;
        while self.kind(inner) == k::PARENTHESIZED_TYPE {
            inner = self.child(inner, F::Type);
        }
        match self.kind(inner) {
            k::TYPE_REFERENCE | k::TYPE_QUERY | k::INDEXED_ACCESS_TYPE => self.reuse_type_worker(inner, builder, failed),
            k::TYPE_OPERATOR if self.operator(inner) == k::KEY_OF_KEYWORD => self.reuse_type_worker(inner, builder, failed),
            _ => Some(self.reuse_type(node, builder, failed)),
        }
    }

    fn reuse_types(&mut self, nodes: Vec<Node>, builder: &mut Builder, failed: &mut bool) -> Vec<Printed> {
        nodes.into_iter().map(|n| self.reuse_type(n, builder, failed)).collect()
    }

    fn reuse_type_arguments(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let arguments = self.elements(node, F::TypeArguments);
        if arguments.is_empty() {
            return Vec::new();
        }
        let printed = self.reuse_types(arguments, builder, failed);
        concat(&[&utf16("<"), &join(printed.into_iter().map(|p| p.text).collect(), ", "), &utf16(">")])
    }

    fn reuse_child(&mut self, node: Node, field: F, builder: &mut Builder, failed: &mut bool) -> Printed {
        let child = self.child(node, field);
        if child.is_none() {
            return Printed::word("any");
        }
        self.reuse_type(child, builder, failed)
    }

    fn reuse_type_worker(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Option<Printed> {
        let kind = self.kind(node);
        Some(match kind {
            // `Object<string, T>` in a comment is written as the index signature it stands for,
            // over several lines wherever it is.
            k::TYPE_REFERENCE if self.is_js_doc_index_signature(node) => {
                let arguments = self.elements(node, F::TypeArguments);
                let key = self.reuse_type(arguments[0], builder, failed).text;
                let value = self.reuse_type(arguments[1], builder, failed).text;
                let member = concat(&[&utf16("[x: "), &key, &utf16("]: "), &value, &utf16(";")]);
                Printed::atom(super::object_literal(vec![member], true))
            }
            k::TYPE_REFERENCE => {
                if !self.can_reuse_type_node(node, builder) {
                    return None;
                }
                let name = self.child(node, F::TypeName);
                let text = if self.entity_name_is_reusable(name, sf::TYPE, builder) {
                    self.reuse_entity_name(name, builder)
                } else {
                    // `serializeTypeName`: the name the symbol has from here.
                    self.serialize_type_name(name, sf::TYPE, builder)?.text
                };
                let arguments = self.reuse_type_arguments(node, builder, failed);
                Printed::atom(concat(&[&text, &arguments]))
            }
            k::TYPE_QUERY => {
                let name = self.child(node, F::ExprName);
                if !self.entity_name_is_reusable(name, sf::VALUE | sf::EXPORT_VALUE, builder) {
                    // `serializeTypeName`: the name the symbol has from here, without the type
                    // arguments that were written.
                    return self.serialize_type_name(name, sf::VALUE, builder);
                }
                let text = self.reuse_entity_name(name, builder);
                let arguments = self.reuse_type_arguments(node, builder, failed);
                Printed::of(Shape::Query, concat(&[&utf16("typeof "), &text, &arguments]))
            }
            k::INDEXED_ACCESS_TYPE => {
                let object = self.reuse_simple_type(self.child(node, F::ObjectType), builder, failed)?.postfix_operand();
                let index = self.reuse_child(node, F::IndexType, builder, failed).text;
                Printed::atom(concat(&[&object, &utf16("["), &index, &utf16("]")]))
            }
            k::TYPE_OPERATOR => {
                let word = match self.operator(node) {
                    k::KEY_OF_KEYWORD => "keyof ",
                    k::UNIQUE_KEYWORD => "unique ",
                    _ => "readonly ",
                };
                let operand = if self.operator(node) == k::KEY_OF_KEYWORD {
                    self.reuse_simple_type(self.child(node, F::Type), builder, failed)?.operator_operand()
                } else {
                    self.reuse_child(node, F::Type, builder, failed).operator_operand()
                };
                Printed::of(Shape::Operator, concat(&[&utf16(word), &operand]))
            }
            k::PARENTHESIZED_TYPE => {
                let inner = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&utf16("("), &inner, &utf16(")")]))
            }
            k::ARRAY_TYPE => {
                let element = self.reuse_child(node, F::ElementType, builder, failed).postfix_operand();
                Printed::atom(concat(&[&element, &utf16("[]")]))
            }
            k::JS_DOC_ALL_TYPE | k::JS_DOC_UNKNOWN_TYPE => Printed::atom(utf16("any")),
            k::JS_DOC_NULLABLE_TYPE | k::JS_DOC_OPTIONAL_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).constituent();
                let other = if kind == k::JS_DOC_NULLABLE_TYPE { " | null" } else { " | undefined" };
                Printed::of(Shape::Union, concat(&[&element, &utf16(other)]))
            }
            k::JS_DOC_NON_NULLABLE_TYPE => return Some(self.reuse_child(node, F::Type, builder, failed)),
            k::JS_DOC_VARIADIC_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).postfix_operand();
                Printed::atom(concat(&[&element, &utf16("[]")]))
            }
            k::OPTIONAL_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).postfix_operand();
                Printed::atom(concat(&[&element, &utf16("?")]))
            }
            k::REST_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&utf16("..."), &element]))
            }
            k::NAMED_TUPLE_MEMBER => {
                let dots = self.marked_token(node, F::DotDotDotToken, "...", builder);
                let question = self.marked_token(node, F::QuestionToken, "?", builder);
                let name = self.name(node);
                let name = self.marked(name, self.text_of_node(name), builder);
                let inner = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&dots, &name, &question, &utf16(": "), &inner]))
            }
            k::TUPLE_TYPE => {
                let elements = self.elements(node, F::Elements);
                let printed = self.reuse_types(elements.clone(), builder, failed);
                let inner = self.join_on_lines(printed.into_iter().map(|p| p.text).collect(), &elements, ", ");
                Printed::atom(concat(&[&utf16("["), &inner, &utf16("]")]))
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                let union = kind == k::UNION_TYPE;
                let types = self.elements(node, F::Types);
                let printed = self.reuse_types(types.clone(), builder, failed);
                let members: Vec<Vec<u16>> =
                    printed.into_iter().map(|p| if union { p.constituent() } else { p.intersection_member() }).collect();
                let shape = if union { Shape::Union } else { Shape::Intersection };
                Printed::of(shape, self.join_on_lines(members, &types, if union { " | " } else { " & " }))
            }
            k::CONDITIONAL_TYPE => {
                let check = self.reuse_child(node, F::CheckType, builder, failed);
                let check = if check.shape == Shape::Conditional || check.shape == Shape::Function {
                    check.wrapped(true)
                } else {
                    check.text
                };
                let extends = self.reuse_child(node, F::ExtendsType, builder, failed).text;
                let when_true = self.reuse_child(node, F::TrueType, builder, failed).text;
                let when_false = self.reuse_child(node, F::FalseType, builder, failed).text;
                let text = concat(&[
                    &check,
                    &utf16(" extends "),
                    &extends,
                    &utf16(" ? "),
                    &when_true,
                    &utf16(" : "),
                    &when_false,
                ]);
                Printed::of(Shape::Conditional, text)
            }
            k::INFER_TYPE => {
                let parameter = self.child(node, F::TypeParameter);
                let printed = self.reuse_type_parameter(parameter, builder, failed);
                Printed::of(Shape::Infer, concat(&[&utf16("infer "), &printed]))
            }
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => {
                let head = self.reuse_signature_head(node, builder, failed);
                let returned = self.reuse_child(node, F::Type, builder, failed).text;
                let mut text = Vec::new();
                if kind == k::CONSTRUCTOR_TYPE {
                    if u::has_syntactic_modifier(self.tree(node), node.id, mf::ABSTRACT) {
                        text.extend(utf16("abstract "));
                    }
                    text.extend(utf16("new "));
                }
                text.extend(head);
                text.extend(utf16(" => "));
                text.extend(returned);
                Printed::of(Shape::Function, text)
            }
            k::TYPE_LITERAL => {
                let members = self.members_of(node);
                let printed: Vec<Vec<u16>> =
                    members.iter().map(|&m| self.reuse_type_member(m, builder, failed)).collect();
                if printed.is_empty() {
                    Printed::word("{}")
                } else if self.keep_source_lines {
                    Printed::atom(super::object_literal_on_lines(printed, &self.literal_breaks(node, &members)))
                } else {
                    Printed::atom(super::object_literal(printed, builder.multiline))
                }
            }
            k::LITERAL_TYPE => {
                let literal = self.child(node, F::Literal);
                if self.kind(literal) == k::PREFIX_UNARY_EXPRESSION {
                    let operand = self.child(literal, F::Operand);
                    Printed::atom(concat(&[&utf16("-"), &self.reused_literal_text(operand)]))
                } else {
                    Printed::atom(self.reused_literal_text(literal))
                }
            }
            k::TYPE_PREDICATE => {
                let asserts = if self.child(node, F::AssertsModifier).is_some() { "asserts " } else { "" };
                let parameter = self.child(node, F::ParameterName);
                // A parameter of the signature the predicate is written on is in scope with it.
                let signature = self.parent(node);
                let own = self.kind(parameter) == k::IDENTIFIER
                    && self
                        .elements(signature, F::Parameters)
                        .into_iter()
                        .any(|p| {
                            let name = self.name(p);
                            self.kind(name) == k::IDENTIFIER && self.text(name) == self.text(parameter)
                        });
                if self.kind(parameter) == k::IDENTIFIER && !own && !self.entity_name_is_reusable(parameter, sf::VALUE, builder) {
                    *failed = true;
                }
                let subject = self.marked(parameter, self.text_of_node(parameter), builder);
                let mut text = concat(&[&utf16(asserts), &subject]);
                let type_node = self.type_node(node);
                if type_node.is_some() {
                    text.extend(utf16(" is "));
                    let inner = self.reuse_type(type_node, builder, failed).text;
                    text.extend(inner);
                }
                Printed::atom(text)
            }
            k::TEMPLATE_LITERAL_TYPE => {
                let head = self.child(node, F::Head);
                let mut text = self.text_of_node(head);
                for span in self.elements(node, F::TemplateSpans) {
                    let inner = self.reuse_child(span, F::Type, builder, failed).text;
                    text.extend(inner);
                    let literal = self.child(span, F::Literal);
                    text.extend(self.text_of_node(literal));
                }
                Printed::atom(text)
            }
            k::MAPPED_TYPE => {
                let template = self.child(node, F::Type);
                if template.is_none() {
                    return None;
                }
                let mut text = utf16("{ ");
                let readonly = self.child(node, F::ReadonlyToken);
                if readonly.is_some() {
                    text.extend(utf16(match self.kind(readonly) {
                        k::PLUS_TOKEN => "+readonly ",
                        k::MINUS_TOKEN => "-readonly ",
                        _ => "readonly ",
                    }));
                }
                let parameter = self.child(node, F::TypeParameter);
                text.push(u16::from(b'['));
                let name = self.name(parameter);
                text.extend(self.text_of_node(name));
                text.extend(utf16(" in "));
                text.extend(self.reuse_child(parameter, F::Constraint, builder, failed).text);
                if self.child(node, F::NameType).is_some() {
                    text.extend(utf16(" as "));
                    text.extend(self.reuse_child(node, F::NameType, builder, failed).text);
                }
                text.push(u16::from(b']'));
                let question = self.child(node, F::QuestionToken);
                if question.is_some() {
                    text.extend(utf16(match self.kind(question) {
                        k::PLUS_TOKEN => "+?",
                        k::MINUS_TOKEN => "-?",
                        _ => "?",
                    }));
                }
                text.extend(utf16(": "));
                text.extend(self.reuse_type(template, builder, failed).text);
                text.extend(utf16("; }"));
                Printed::atom(text)
            }
            // A comment's `import()` type is written back into a declaration file as it stands.
            k::IMPORT_TYPE
                if self.tracked_symbols.is_some()
                    && self.is_in_js_file(node)
                    && self.child(node, F::Attributes).is_none()
                    && self.child(node, F::Argument).is_some() =>
            {
                let type_of = self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_OF != 0;
                let mut text = utf16(if type_of { "typeof import(" } else { "import(" });
                let argument = self.child(node, F::Argument);
                let literal = if self.kind(argument) == k::LITERAL_TYPE { self.child(argument, F::Literal) } else { argument };
                let mut written = self.text_of_node(literal);
                // In one file for all, a module is named by its place in it.
                if self.program.options.text("outFile").is_some() {
                    let module = self.resolve_external_module_name(node, literal, true);
                    if module != 0 {
                        if let Some(specifier) = self.module_specifier_of(module) {
                            written = concat(&[&utf16("\""), &specifier, &utf16("\"")]);
                        }
                    }
                }
                text.extend(self.marked(literal, written, builder));
                text.push(u16::from(b')'));
                let qualifier = self.child(node, F::Qualifier);
                if qualifier.is_some() {
                    text.push(u16::from(b'.'));
                    let written = self.text_of_node(qualifier);
                    text.extend(self.marked(qualifier, written, builder));
                }
                let arguments = self.elements(node, F::TypeArguments);
                if !arguments.is_empty() {
                    let printed = self.reuse_types(arguments, builder, failed);
                    text.push(u16::from(b'<'));
                    text.extend(join(printed.into_iter().map(|p| p.text).collect(), ", "));
                    text.push(u16::from(b'>'));
                }
                Printed::atom(self.marked(node, text, builder))
            }
            k::IMPORT_TYPE => return None,
            _ => {
                let (t, _) = self.reused_node_type(node, builder);
                // Keywords and `this`.
                if self.ty(t).flags & tf::OBJECT == 0 || kind == k::THIS_TYPE {
                    Printed::atom(self.text_of_node(node))
                } else {
                    return None;
                }
            }
        })
    }

    fn is_parameter_symbol(&self, symbol: SymbolId) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        declaration.is_some() && u::is_part_of_parameter_declaration(self.tree(declaration), declaration.id)
    }

    /// Whether a name is local to a function or block, and so never visible to declarations
    /// (`isDeclarationVisible`). Type parameters and parameters are seen where they resolve.
    fn is_declared_inside_a_function(&mut self, symbol: SymbolId) -> bool {
        if self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 || self.is_parameter_symbol(symbol) {
            return false;
        }
        let Some(&declaration) = self.symbol(symbol).declarations.first() else { return false };
        let mut node = self.parent(declaration);
        while node.is_some() {
            match self.kind(node) {
                k::SOURCE_FILE | k::MODULE_DECLARATION => return false,
                k::BLOCK => return true,
                _ => node = self.parent(node),
            }
        }
        false
    }

    fn serialize_type_name(&mut self, name: Node, meaning: u32, builder: &mut Builder) -> Option<Printed> {
        let symbol = self.resolve_entity_name(name, meaning, true, false, Node::NONE);
        if symbol == 0 {
            return None;
        }
        // It can be named if a chain leads to it from here or a module exports it. A name that
        // resolves to nothing is written as the first import here that resolves to nothing too.
        let exported = symbol != self.unknown_symbol
            && (self.symbol(symbol).parent != 0 || self.is_exported_from_its_module(symbol));
        if self.is_declared_inside_a_function(symbol) {
            return None;
        }
        if !exported {
            let chain = self.accessible_symbol_chain(symbol, builder.enclosing, meaning)?;
            let first = chain.first().copied()?;
            if self.symbol(first).flags & sf::ALIAS != 0 && self.is_imported_by_a_comment(first) {
                return None;
            }
        }
        Some(self.print_symbol(symbol, builder, meaning, None))
    }

    /// TypeScript copies every node it reuses, and a copy is written from its value rather than
    /// from what the source spells.
    fn reused_literal_text(&mut self, literal: Node) -> Vec<u16> {
        match self.kind(literal) {
            k::NUMERIC_LITERAL => number_to_string(string_to_number(self.text_u16(literal))),
            k::STRING_LITERAL => super::quoted(self.text_u16(literal), 34),
            _ => self.text_of_node(literal),
        }
    }

    fn reuse_entity_name(&mut self, name: Node, builder: &Builder) -> Vec<u16> {
        let text = match self.kind(name) {
            k::QUALIFIED_NAME => {
                let left = self.child(name, F::Left);
                let right = self.child(name, F::Right);
                let right_text = self.marked(right, self.text_of_node(right), builder);
                concat(&[&self.reuse_entity_name(left, builder), &utf16("."), &right_text])
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                let left = self.expression(name);
                let right = self.name(name);
                let right_text = self.marked(right, self.text_of_node(right), builder);
                concat(&[&self.reuse_entity_name(left, builder), &utf16("."), &right_text])
            }
            _ => self.text_of_node(name),
        };
        self.marked(name, text, builder)
    }

    fn reuse_type_parameter(&mut self, parameter: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let mut text = Vec::new();
        for modifier in self.elements(parameter, F::Modifiers) {
            text.extend(self.text_of_node(modifier));
            text.push(u16::from(b' '));
        }
        let name = self.name(parameter);
        let name_text = self.marked(name, self.text_of_node(name), builder);
        text.extend(name_text);
        for (field, word) in [(F::Constraint, " extends "), (F::Default, " = ")] {
            let child = self.child(parameter, field);
            if child.is_some() {
                text.extend(utf16(word));
                let inner = self.reuse_type(child, builder, failed).text;
                text.extend(inner);
            }
        }
        text
    }

    /// `<T>(a: A)` of a written signature.
    fn reuse_signature_head(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let type_parameters = self.elements(node, F::TypeParameters);
        let mut text = Vec::new();
        if !type_parameters.is_empty() {
            let printed: Vec<Vec<u16>> =
                type_parameters.into_iter().map(|p| self.reuse_type_parameter(p, builder, failed)).collect();
            text = concat(&[&utf16("<"), &join(printed, ", "), &utf16(">")]);
        }
        let parameters = self.parameters_of(node);
        let printed: Vec<Vec<u16>> = parameters.into_iter().map(|p| self.reuse_parameter(p, builder, failed)).collect();
        text.extend(concat(&[&utf16("("), &join(printed, ", "), &utf16(")")]));
        text
    }

    fn reuse_parameter(&mut self, parameter: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let dots = self.marked_token(parameter, F::DotDotDotToken, "...", builder);
        let question = self.marked_token(parameter, F::QuestionToken, "?", builder);
        let name = self.name(parameter);
        let written = self.print_binding_name(name);
        let name = self.marked(name, written, builder);
        let type_node = self.type_node(parameter);
        let t = if type_node.is_some() { self.reuse_type(type_node, builder, failed).text } else { utf16("any") };
        concat(&[&dots, &name, &question, &utf16(": "), &t])
    }

    /// The name of a member of a written type literal.
    fn reuse_member_name(&mut self, name: Node, builder: &Builder, failed: &mut bool) -> Vec<u16> {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.expression(name);
            if matches!(self.kind(expression), k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION) {
                if !self.entity_name_is_reusable(expression, sf::VALUE | sf::EXPORT_VALUE, builder) {
                    *failed = true;
                }
                return concat(&[&utf16("["), &self.reuse_entity_name(expression, builder), &utf16("]")]);
            }
        }
        self.reused_literal_text(name)
    }

    fn reuse_type_member(&mut self, member: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let kind = self.kind(member);
        let mut text = Vec::new();
        for modifier in self.elements(member, F::Modifiers) {
            if self.kind(modifier) == k::READONLY_KEYWORD {
                text.extend(self.marked(modifier, utf16("readonly"), builder));
                text.push(u16::from(b' '));
            }
        }
        let name = self.name(member);
        let name = if name.is_some() {
            let written = self.reuse_member_name(name, builder, failed);
            self.marked(name, written, builder)
        } else {
            Vec::new()
        };
        let question = self.marked_token(member, F::QuestionToken, "?", builder);
        let type_node = self.type_node(member);
        let annotation = |checker: &mut Self, builder: &mut Builder, failed: &mut bool| {
            if type_node.is_some() {
                checker.reuse_type(type_node, builder, failed).text
            } else {
                utf16("any")
            }
        };
        match kind {
            k::PROPERTY_SIGNATURE => {
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&name, &question, &utf16(": "), &t]));
            }
            k::INDEX_SIGNATURE => {
                let parameters = self.parameters_of(member);
                let printed: Vec<Vec<u16>> =
                    parameters.into_iter().map(|p| self.reuse_parameter(p, builder, failed)).collect();
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&utf16("["), &join(printed, ", "), &utf16("]: "), &t]));
            }
            k::GET_ACCESSOR => {
                let head = self.reuse_signature_head(member, builder, failed);
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&utf16("get "), &name, &head, &utf16(": "), &t]));
            }
            k::SET_ACCESSOR => {
                let head = self.reuse_signature_head(member, builder, failed);
                text.extend(concat(&[&utf16("set "), &name, &head]));
            }
            _ => {
                if kind == k::CONSTRUCT_SIGNATURE {
                    text.extend(utf16("new "));
                }
                let head = self.reuse_signature_head(member, builder, failed);
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&name, &question, &head, &utf16(": "), &t]));
            }
        }
        text.push(u16::from(b';'));
        self.marked(member, text, builder)
    }
}

/// Where a copied node stands in the source, in characters no type is written with.
pub(super) fn place_mark(position: usize) -> Vec<u16> {
    let unit = |part: usize| (0xE000 + part.min(0x18ff)) as u16;
    vec![ferroedit_ts_emit::PLACE_MARK, unit(position >> 12), unit(position & 0xfff)]
}
