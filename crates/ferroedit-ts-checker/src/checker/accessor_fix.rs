//! TypeScript's `fixPropertyOverrideAccessor` quick fix: a property that stands against an
//! accessor of the same name becomes a private field with `get` and `set`.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::Line;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;

impl<'p> Checker<'p> {
    pub(crate) fn fix_property_override_accessor(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = if token.written { token.node } else { return };
        let declaration = if code == d::_0_is_defined_as_an_accessor_in_class_1_but_is_overridden_here_in_2_as_an_instance_property.code {
            self.find_ancestor(node, |c, n| c.is_convertible_property(n))
        } else {
            // The accessor is what stands against the base class's property, so that one changes.
            let accessor = self.parent(node);
            if !accessor.is_some() || !matches!(self.kind(accessor), k::GET_ACCESSOR | k::SET_ACCESSOR) {
                return;
            }
            let written = self.name(accessor);
            if self.kind(written) == k::COMPUTED_PROPERTY_NAME {
                return;
            }
            let class = self.parent(accessor);
            let base = self.base_class_expression(class);
            if !base.is_some() {
                return;
            }
            let symbol = self.get_symbol_at_location(base);
            if symbol == 0 {
                return;
            }
            let t = self.get_declared_type_of_symbol(symbol);
            let name = self.atom(&String::from_utf16_lossy(self.text_u16(written)));
            let property = self.get_property_of_type(t, name);
            if property == 0 {
                return;
            }
            let value = self.symbol(property).value_declaration;
            if !value.is_some() {
                return;
            }
            self.find_ancestor(value, |c, n| c.is_convertible_property(n))
        };
        if !declaration.is_some() || self.kind(declaration) == k::PROPERTY_ASSIGNMENT {
            return;
        }
        let mut fixes_there;
        let target = if declaration.file == fixes.file {
            fixes
        } else {
            fixes_there = self.fix_context(declaration.file, &fixes.options);
            fixes_there.origin = fixes.origin;
            &mut fixes_there
        };
        let mut tracker = Tracker::default();
        if self.generate_accessors(target, &mut tracker, declaration) {
            self.fix_if_changed(target, tracker, "fixPropertyOverrideAccessor", description(d::Generate_get_and_set_accessors, &[]), out);
        }
    }

    /// A property declaration or a constructor parameter that is a property.
    fn is_convertible_property(&self, node: Node) -> bool {
        match self.kind(node) {
            k::PROPERTY_DECLARATION | k::PROPERTY_ASSIGNMENT => true,
            k::PARAMETER => {
                self.kind(self.parent(node)) == k::CONSTRUCTOR
                    && self.elements(node, F::Modifiers).into_iter().any(|m| {
                        matches!(self.kind(m), k::PUBLIC_KEYWORD | k::PRIVATE_KEYWORD | k::PROTECTED_KEYWORD | k::READONLY_KEYWORD | k::OVERRIDE_KEYWORD)
                    })
            }
            _ => false,
        }
    }

    fn base_class_expression(&self, class: Node) -> Node {
        for clause in self.elements(class, F::HeritageClauses) {
            let Some(&first) = self.elements(clause, F::Types).first() else { continue };
            if self.source(clause)[self.fix_start(clause) as usize..].starts_with(&units("extends")) {
                let mut expression = self.expression(first);
                while self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
                    expression = self.expression(expression);
                }
                return expression;
            }
        }
        Node::NONE
    }

    /// `generateAccessorFromProperty`
    fn generate_accessors(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, declaration: Node) -> bool {
        let written = self.name(declaration);
        let string = self.kind(written) == k::STRING_LITERAL;
        if self.kind(written) != k::IDENTIFIER && !string {
            return false;
        }
        let modifiers = self.elements(declaration, F::Modifiers);
        let (mut access, mut is_static, mut readonly, mut decorators) = (None, false, false, Vec::new());
        for &modifier in &modifiers {
            match self.kind(modifier) {
                k::PUBLIC_KEYWORD => access = Some("public "),
                k::PRIVATE_KEYWORD => access = Some("private "),
                k::PROTECTED_KEYWORD => access = Some("protected "),
                k::STATIC_KEYWORD => is_static = true,
                k::READONLY_KEYWORD => readonly = true,
                k::DECORATOR => {
                    decorators.extend(self.node_text(modifier));
                    decorators.push(10);
                }
                _ => return false,
            }
        }
        let parameter = self.kind(declaration) == k::PARAMETER;
        let class = if parameter { self.parent(self.parent(declaration)) } else { self.parent(declaration) };
        if !matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            return false;
        }
        let used = self.identifiers_of(fixes.text);
        let unique = |base: &[u16]| {
            let mut name = base.to_vec();
            let mut i = 1;
            while used.contains(&name) {
                name = [base.to_vec(), units(&format!("_{i}"))].concat();
                i += 1;
            }
            name
        };
        let name = self.text_u16(written).to_vec();
        let underscored = name.first() == Some(&u16::from(b'_'));
        let field = if underscored { name.clone() } else { unique(&[units("_"), name.clone()].concat()) };
        let accessor = if underscored { unique(&name[1..]) } else { name.clone() };
        let quoted = |text: &[u16]| if string { [units("\""), text.to_vec(), units("\"")].concat() } else { text.to_vec() };
        let javascript = self.is_in_js_file(declaration);
        let static_ = if is_static { "static " } else { "" };
        let (accessor_modifiers, field_modifiers) = if javascript {
            let kept = format!("{}{static_}{}", access.unwrap_or(""), if readonly { "readonly " } else { "" });
            (units(&kept), units(&kept))
        } else {
            let shown = if access == Some("protected ") { "protected " } else { "public " };
            let field = format!("private {static_}{}", if readonly { "readonly " } else { "" });
            (units(&format!("{shown}{static_}")), units(&field))
        };
        // The annotation, with `undefined` for an optional property whose type lacks it.
        let type_node = self.child(declaration, F::Type);
        let optional = self.child(declaration, F::QuestionToken);
        let mut annotation = Vec::new();
        if type_node.is_some() {
            let mut text = self.printed_source(fixes, type_node);
            if !parameter && optional.is_some() {
                let t = self.get_type_from_type_node(type_node);
                let undefined = self.intrinsics.undefined;
                if !self.is_type_assignable_to(undefined, t) {
                    if matches!(self.kind(type_node), k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE) {
                        text = [units("("), text, units(")")].concat();
                    }
                    text.extend(units(" | undefined"));
                }
            }
            annotation = [units(": "), text].concat();
        }
        let exclamation = self.child(declaration, F::ExclamationToken);
        let mark = if optional.is_some() { units("?") } else if exclamation.is_some() { units("!") } else { Vec::new() };
        let initializer = self.initializer(declaration);
        let mut field_text = [decorators, field_modifiers, quoted(&field), mark, annotation.clone()].concat();
        if initializer.is_some() {
            field_text.extend(units(" = "));
            field_text.extend(self.printed_source(fixes, initializer));
        }
        if !parameter {
            field_text.push(u16::from(b';'));
        }
        self.replace(tracker, declaration, field_text);

        let head = if is_static { self.text_u16(self.name(class)).to_vec() } else { units("this") };
        let member = if string {
            [head, units("["), quoted(&field), units("]")].concat()
        } else {
            [head, units("."), field.clone()].concat()
        };
        let get: Vec<Line> = vec![
            (0, [accessor_modifiers.clone(), units("get "), quoted(&accessor), units("()"), annotation.clone(), units(" {")].concat()),
            (1, [units("return "), member.clone(), units(";")].concat()),
            (0, units("}")),
        ];
        let set: Vec<Line> = vec![
            (0, [accessor_modifiers, units("set "), quoted(&accessor), units("(value"), annotation, units(") {")].concat()),
            (1, [member, units(" = value;")].concat()),
            (0, units("}")),
        ];
        if parameter {
            let accessors: Vec<&[Line]> = if readonly { vec![&get] } else { vec![&get, &set] };
            self.insert_at_start(fixes, tracker, class, &accessors);
        } else {
            self.insert_after_member(fixes, tracker, declaration, &get);
            if !readonly {
                self.insert_after_member(fixes, tracker, declaration, &set);
            }
        }
        // A read-only property's writes in the constructor go to the field.
        if readonly {
            let constructor = self.elements(class, F::Members).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR && self.body(m).is_some());
            if let Some(constructor) = constructor {
                let body = self.body(constructor);
                self.rename_writes(tracker, body, &name, &field);
            }
        }
        true
    }

    fn rename_writes(&mut self, tracker: &mut Tracker, node: Node, name: &[u16], field: &[u16]) {
        let kind = self.kind(node);
        if matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) && self.kind(self.expression(node)) == k::THIS_KEYWORD {
            let parent = self.parent(node);
            let written = match self.kind(parent) {
                k::BINARY_EXPRESSION => {
                    let operator = self.kind(self.child(parent, F::OperatorToken));
                    self.child(parent, F::Left) == node && (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator)
                }
                k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => {
                    let text = self.node_text(parent);
                    text.starts_with(&units("++")) || text.starts_with(&units("--")) || text.ends_with(&units("++")) || text.ends_with(&units("--"))
                }
                _ => false,
            };
            if written {
                if kind == k::PROPERTY_ACCESS_EXPRESSION {
                    let member = self.name(node);
                    if self.text_u16(member) == name {
                        tracker.changes.push((node.file, self.fix_start(member), self.end(member), field.to_vec()));
                    }
                } else {
                    let argument = self.child(node, F::ArgumentExpression);
                    if self.kind(argument) == k::STRING_LITERAL && self.text_u16(argument) == name {
                        let text = [units("\""), field.to_vec(), units("\"")].concat();
                        tracker.changes.push((node.file, self.fix_start(argument), self.end(argument), text));
                    }
                }
            }
        }
        if !self.is_function_like_declaration(node) && !matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            for child in self.children(node) {
                self.rename_writes(tracker, child, name, field);
            }
        }
    }
}
