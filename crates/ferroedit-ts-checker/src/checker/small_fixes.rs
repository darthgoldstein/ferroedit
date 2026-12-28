//! TypeScript's quick fixes `addMissingAsync`, `classSuperMustPrecedeThisAccess` and
//! `fixConvertToMappedObjectType`.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::printer::{print_node, Replacements};
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::Node;
use super::Checker;

impl<'p> Checker<'p> {
    fn node_printed(&self, fixes: &Fixes, node: Node) -> Vec<u16> {
        print_node(self.tree(node), fixes.text, node.id, &Replacements::new())
    }

    pub(crate) fn fix_missing_async(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let file = fixes.file as usize;
        let span = self.semantic_diagnostics(file).into_iter().find_map(|x| {
            if x.start != start || x.length != length || x.message.code != code {
                return None;
            }
            x.related.iter().find(|r| r.message.code == d::Did_you_mean_to_mark_this_function_as_async.code).map(|r| (r.start, r.start + r.length))
        });
        let Some((from, to)) = span else { return };
        let token = self.token_for(fixes, from);
        let mut node = token.node;
        loop {
            if node.is_none() || self.fix_start(node) < from || self.end(node) > to {
                return;
            }
            let function = matches!(self.kind(node), k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION);
            if function && self.fix_start(node) == from && self.end(node) == to {
                break;
            }
            node = self.parent(node);
        }
        // The function is written anew with the modifier after the ones it has.
        let mut text = self.node_printed(fixes, node);
        let keyword = match self.kind(node) {
            k::ARROW_FUNCTION => Vec::new(),
            k::METHOD_DECLARATION => self.node_printed(fixes, self.name(node)),
            _ => units("function"),
        };
        if self.kind(node) == k::ARROW_FUNCTION {
            let parameters = self.parameters_of(node);
            if let [only] = parameters[..] {
                let written = self.node_printed(fixes, only);
                if text.starts_with(&written) {
                    text = [units("("), written.clone(), units(")"), text[written.len()..].to_vec()].concat();
                }
            }
        }
        let at = if keyword.is_empty() { 0 } else { text.windows(keyword.len()).position(|w| w == keyword).unwrap_or(0) };
        text.splice(at..at, units("async "));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, node, text);
        self.fix_if_changed(fixes, tracker, "addMissingAsync", description(d::Add_async_modifier_to_containing_function, &[]), out);
    }

    pub(crate) fn fix_super_first(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start).node;
        if token.is_none() || self.kind(token) != k::THIS_KEYWORD {
            return;
        }
        let mut constructor = self.parent(token);
        while constructor.is_some() && !self.is_function_like(constructor) {
            constructor = self.parent(constructor);
        }
        if constructor.is_none() || self.kind(constructor) != k::CONSTRUCTOR {
            return;
        }
        let body = self.child(constructor, F::Body);
        if body.is_none() {
            return;
        }
        let call = self.find_super_call(body);
        if !call.is_some() {
            return;
        }
        let expression = self.child(call, F::Expression);
        let reads_this = self.elements(expression, F::Arguments).into_iter().any(|a| {
            self.kind(a) == k::PROPERTY_ACCESS_EXPRESSION && self.child(a, F::Expression) == token
        });
        let Some(&first) = self.elements(body, F::Statements).first() else { return };
        let (from, to) = (self.fix_start(body), self.end(body));
        // A constructor on one line would be written over the call that is taken out.
        if reads_this || !fixes.text[from as usize..to as usize].iter().any(|&c| c == 10 || c == 13) {
            return;
        }
        let written = self.node_printed(fixes, call);
        let mut tracker = Tracker::default();
        self.insert_before_statement(fixes, &mut tracker, first, written);
        tracker.delete(call);
        self.fix_if_changed(fixes, tracker, "classSuperMustPrecedeThisAccess", description(d::Make_super_call_the_first_statement_in_the_constructor, &[]), out);
    }

    fn find_super_call(&self, n: Node) -> Node {
        if self.kind(n) == k::EXPRESSION_STATEMENT {
            let e = self.child(n, F::Expression);
            if self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD {
                return n;
            }
        }
        if self.is_function_like(n) {
            return Node::NONE;
        }
        for child in self.children(n) {
            let found = self.find_super_call(child);
            if found.is_some() {
                return found;
            }
        }
        Node::NONE
    }

    pub(crate) fn fix_mapped_object_type(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start).node;
        if token.is_none() {
            return;
        }
        let signature = self.parent(self.parent(token));
        if signature.is_none() || self.kind(signature) != k::INDEX_SIGNATURE {
            return;
        }
        let mut container = self.parent(signature);
        if self.kind(container) != k::INTERFACE_DECLARATION {
            container = self.parent(container);
            if container.is_none() || self.kind(container) != k::TYPE_ALIAS_DECLARATION {
                return;
            }
        }
        let interface = self.kind(container) == k::INTERFACE_DECLARATION;
        let members = if interface { self.elements(container, F::Members) } else { self.elements(self.child(container, F::Type), F::Members) };
        let Some(&parameter) = self.parameters_of(signature).first() else { return };
        let name = self.node_printed(fixes, self.name(parameter));
        let over = self.node_printed(fixes, self.type_node(parameter));
        let value = self.node_printed(fixes, self.type_node(signature));
        let readonly = self.elements(signature, F::Modifiers).into_iter().any(|m| self.kind(m) == k::READONLY_KEYWORD);
        let optional = self.child(signature, F::QuestionToken).is_some();
        let mapped = [
            units(if readonly { "{\nreadonly [" } else { "{\n[" }), name, units(" in "), over,
            units(if optional { "]?: " } else { "]: " }), value, units(";\n}"),
        ].concat();
        let mut parts: Vec<Vec<u16>> = Vec::new();
        if interface {
            for clause in self.elements(container, F::HeritageClauses) {
                for supertype in self.elements(clause, F::Types) {
                    parts.push(self.node_printed(fixes, supertype));
                }
            }
        }
        parts.push(mapped);
        let others: Vec<Node> = members.into_iter().filter(|&m| self.kind(m) != k::INDEX_SIGNATURE).collect();
        if !others.is_empty() {
            let mut literal = units("{\n");
            for member in others {
                let mut text = self.node_printed(fixes, member);
                while matches!(text.last(), Some(&c) if c == u16::from(b';') || c == u16::from(b',')) {
                    text.pop();
                }
                literal.extend(text);
                literal.extend(units(";\n"));
            }
            literal.push(u16::from(b'}'));
            parts.push(literal);
        }
        let mut text = Vec::new();
        for modifier in self.elements(container, F::Modifiers) {
            text.extend(self.node_printed(fixes, modifier));
            text.push(u16::from(b' '));
        }
        let type_name = self.text_u16(self.name(container)).to_vec();
        text.extend(units("type "));
        text.extend(type_name.iter());
        let parameters = self.elements(container, F::TypeParameters);
        for (i, &parameter) in parameters.iter().enumerate() {
            text.extend(units(if i == 0 { "<" } else { ", " }));
            text.extend(self.node_printed(fixes, parameter));
        }
        if !parameters.is_empty() {
            text.push(u16::from(b'>'));
        }
        text.extend(units(" = "));
        text.extend(parts.join(units(" & ").as_slice()));
        text.push(u16::from(b';'));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, container, text);
        self.fix_if_changed(fixes, tracker, "fixConvertToMappedObjectType", description(d::Convert_0_to_mapped_object_type, &[&type_name]), out);
    }
}
