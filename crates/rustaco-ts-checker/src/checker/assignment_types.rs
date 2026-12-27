//! The type of a property declared by assigning to it: `getWidenedTypeForAssignmentDeclaration`,
//! for the expando properties TypeScript files have. What only JavaScript files declare this way
//! is not ported.

use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{type_flags as tf, union_reduction};

impl<'p> Checker<'p> {
    pub(crate) fn get_widened_type_for_assignment_declaration(&mut self, symbol: SymbolId, resolved: SymbolId) -> TypeId {
        let value = self.symbol(symbol).value_declaration;
        let container = self.assigned_expando_initializer(value);
        if container.is_some() {
            if self.is_in_js_file(container) {
                self.unported("expando symbols in JavaScript");
            }
            let t = self.check_expression_cached(container, 0);
            return self.get_widened_literal_type(t);
        }
        let mut types: Vec<TypeId> = Vec::new();
        let mut annotated = None;
        for declaration in self.symbol(symbol).declarations.clone() {
            let expression = match self.kind(declaration) {
                k::BINARY_EXPRESSION => declaration,
                k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION
                    if self.kind(self.parent(declaration)) == k::BINARY_EXPRESSION =>
                {
                    self.parent(declaration)
                }
                _ => continue,
            };
            if self.is_in_js_file(expression) {
                self.unported("alias targets of JavaScript assignments");
            }
            annotated = self.annotated_type_for_assignment_declaration(annotated, expression, symbol);
            if annotated.is_none() {
                let initialized = self.initializer_type_of_assignment_declaration(expression, resolved);
                types.push(initialized);
            }
        }
        let t = match annotated {
            Some(t) => t,
            None => {
                if types.is_empty() {
                    return self.intrinsics.error;
                }
                self.get_union_type_ex(&types, union_reduction::LITERAL, 0, None, 0)
            }
        };
        let t = self.add_optionality(t, false, false);
        self.get_widened_type(t)
    }

    /// `getAssignedExpandoInitializer`, of a declaration written as an assignment.
    fn assigned_expando_initializer(&mut self, node: Node) -> Node {
        if node.is_none() {
            return Node::NONE;
        }
        let parent = self.parent(node);
        if parent.is_none() || self.kind(parent) != k::BINARY_EXPRESSION || self.operator(parent) != k::EQUALS_TOKEN {
            return Node::NONE;
        }
        let left = self.child(parent, F::Left);
        let right = self.child(parent, F::Right);
        let prototype = u::is_prototype_access(self.tree(left), left.id);
        let found = self.expando_initializer_of(right, prototype);
        if found.is_some() {
            return found;
        }
        // `a.b = a.b || {}`
        if self.kind(right) == k::BINARY_EXPRESSION
            && matches!(self.operator(right), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
        {
            let fallback = self.child(right, F::Right);
            let found = self.expando_initializer_of(fallback, prototype);
            if found.is_some() {
                self.unported("expando initializers in flow analysis");
            }
        }
        Node::NONE
    }

    fn expando_initializer_of(&self, initializer: Node, prototype: bool) -> Node {
        match self.kind(initializer) {
            k::CALL_EXPRESSION => {
                let expression = self.expression(initializer);
                let called = self.at(expression, u::skip_parentheses(self.tree(expression), expression.id));
                if matches!(self.kind(called), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                    initializer
                } else {
                    Node::NONE
                }
            }
            k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION | k::ARROW_FUNCTION => initializer,
            k::OBJECT_LITERAL_EXPRESSION if prototype || self.elements(initializer, F::Properties).is_empty() => initializer,
            _ => Node::NONE,
        }
    }

    fn annotated_type_for_assignment_declaration(
        &mut self,
        declared: Option<TypeId>,
        expression: Node,
        symbol: SymbolId,
    ) -> Option<TypeId> {
        let parent = self.symbol(symbol).parent;
        if parent != 0 {
            let owner = self.function_expression_parent_or_self(parent);
            let value = self.symbol(owner).value_declaration;
            if value.is_some() {
                let annotation = self.get_effective_type_annotation_node(value);
                if annotation.is_some() {
                    let t = self.get_type_from_type_node(annotation);
                    let name = self.symbol(symbol).name;
                    let property = self.get_property_of_type(t, name);
                    if property != 0 {
                        return Some(self.get_non_missing_type_of_symbol(property));
                    }
                }
            }
        }
        let _ = expression;
        declared
    }

    /// The variable a function expression is assigned to stands for the function.
    fn function_expression_parent_or_self(&mut self, symbol: SymbolId) -> SymbolId {
        let value = self.symbol(symbol).value_declaration;
        if value.is_some() && matches!(self.kind(value), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION) {
            let parent = self.parent(value);
            if self.kind(parent) == k::VARIABLE_DECLARATION {
                return self.node_symbol(parent);
            }
        }
        symbol
    }

    fn initializer_type_of_assignment_declaration(&mut self, expression: Node, resolved: SymbolId) -> TypeId {
        if self.kind(expression) != k::BINARY_EXPRESSION {
            return self.intrinsics.never;
        }
        if resolved != 0 {
            return self.get_type_of_symbol(resolved);
        }
        let right = self.child(expression, F::Right);
        let t = self.check_expression_cached(right, 0);
        let t = self.get_widened_literal_type(t);
        if self.flags(t) & tf::UNIQUE_ES_SYMBOL != 0 {
            return self.intrinsics.es_symbol;
        }
        t
    }
}
