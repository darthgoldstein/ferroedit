//! `createParenthesizerRules`: where the compiler adds parentheses to a tree that lacks them.

use ferroedit_ts_syntax::ast::{flags, NodeId, Tree};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

/// The place an expression or type is written in.
#[derive(Clone, Copy)]
pub enum Paren {
    None,
    LeftSideOfAccess,
    ExpressionOfNew,
    PrefixOperand,
    PostfixOperand,
    DisallowedComma,
    LeftOfBinary(u16),
    RightOfBinary(u16, NodeId),
    ComputedPropertyName,
    ConditionOfConditional,
    BranchOfConditional,
    ExportDefault,
    ExpressionStatement,
    ConciseBody,
    CheckType,
    ExtendsType,
    UnionConstituent,
    IntersectionConstituent,
    TypeOperand,
    ReadonlyOperand,
    PostfixTypeOperand,
    OptionalElement,
}

fn skip_partial(tree: &Tree, mut n: NodeId) -> NodeId {
    while tree.kind(n) == k::PARTIALLY_EMITTED_EXPRESSION {
        n = tree.child(n, F::Expression);
    }
    n
}

fn operator(tree: &Tree, n: NodeId) -> u16 {
    match tree.kind(n) {
        k::BINARY_EXPRESSION => tree.kind(tree.child(n, F::OperatorToken)),
        k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => tree.node(n).aux as u16,
        kind => kind,
    }
}

fn is_assignment(operator: u16) -> bool {
    (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator)
}

/// `getBinaryOperatorPrecedence`
fn binary_precedence(kind: u16) -> i32 {
    match kind {
        k::QUESTION_QUESTION_TOKEN | k::BAR_BAR_TOKEN => 5,
        k::AMPERSAND_AMPERSAND_TOKEN => 6,
        k::BAR_TOKEN => 7,
        k::CARET_TOKEN => 8,
        k::AMPERSAND_TOKEN => 9,
        k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN => 10,
        k::LESS_THAN_TOKEN | k::GREATER_THAN_TOKEN | k::LESS_THAN_EQUALS_TOKEN | k::GREATER_THAN_EQUALS_TOKEN
        | k::INSTANCE_OF_KEYWORD | k::IN_KEYWORD | k::AS_KEYWORD | k::SATISFIES_KEYWORD => 11,
        k::LESS_THAN_LESS_THAN_TOKEN | k::GREATER_THAN_GREATER_THAN_TOKEN | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN => 12,
        k::PLUS_TOKEN | k::MINUS_TOKEN => 13,
        k::ASTERISK_TOKEN | k::SLASH_TOKEN | k::PERCENT_TOKEN => 14,
        k::ASTERISK_ASTERISK_TOKEN => 15,
        _ => -1,
    }
}

/// `getOperatorPrecedence`
fn precedence(kind: u16, operator: u16, has_arguments: bool) -> i32 {
    match kind {
        k::COMMA_LIST_EXPRESSION => 0,
        k::SPREAD_ELEMENT => 1,
        k::YIELD_EXPRESSION => 2,
        k::CONDITIONAL_EXPRESSION => 4,
        k::BINARY_EXPRESSION => match operator {
            k::COMMA_TOKEN => 0,
            op if is_assignment(op) => 3,
            op => binary_precedence(op),
        },
        k::TYPE_ASSERTION_EXPRESSION | k::NON_NULL_EXPRESSION | k::PREFIX_UNARY_EXPRESSION | k::TYPE_OF_EXPRESSION
        | k::VOID_EXPRESSION | k::DELETE_EXPRESSION | k::AWAIT_EXPRESSION => 16,
        k::POSTFIX_UNARY_EXPRESSION => 17,
        k::CALL_EXPRESSION => 18,
        k::NEW_EXPRESSION => {
            if has_arguments {
                19
            } else {
                18
            }
        }
        k::TAGGED_TEMPLATE_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::META_PROPERTY => 19,
        k::AS_EXPRESSION | k::SATISFIES_EXPRESSION => 11,
        k::THIS_KEYWORD | k::SUPER_KEYWORD | k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::NULL_KEYWORD | k::TRUE_KEYWORD
        | k::FALSE_KEYWORD | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL | k::ARRAY_LITERAL_EXPRESSION
        | k::OBJECT_LITERAL_EXPRESSION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION
        | k::REGULAR_EXPRESSION_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_EXPRESSION
        | k::PARENTHESIZED_EXPRESSION | k::OMITTED_EXPRESSION | k::JSX_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_FRAGMENT => 20,
        _ => -1,
    }
}

fn expression_precedence(tree: &Tree, n: NodeId) -> i32 {
    let kind = tree.kind(n);
    let arguments = kind == k::NEW_EXPRESSION && tree.list(n, F::Arguments).is_some();
    precedence(kind, operator(tree, n), arguments)
}

/// 1 where the operator groups from the right.
fn right_associative(kind: u16, operator: u16, has_arguments: bool) -> bool {
    match kind {
        k::NEW_EXPRESSION => !has_arguments,
        k::PREFIX_UNARY_EXPRESSION | k::TYPE_OF_EXPRESSION | k::VOID_EXPRESSION | k::DELETE_EXPRESSION | k::AWAIT_EXPRESSION
        | k::CONDITIONAL_EXPRESSION | k::YIELD_EXPRESSION => true,
        k::BINARY_EXPRESSION => operator == k::ASTERISK_ASTERISK_TOKEN || is_assignment(operator),
        _ => false,
    }
}

fn literal_kind_of_plus(tree: &Tree, n: NodeId) -> u16 {
    let n = skip_partial(tree, n);
    let kind = tree.kind(n);
    if (k::NUMERIC_LITERAL..=k::NO_SUBSTITUTION_TEMPLATE_LITERAL).contains(&kind) {
        return kind;
    }
    if kind == k::BINARY_EXPRESSION && operator(tree, n) == k::PLUS_TOKEN {
        let left = literal_kind_of_plus(tree, tree.child(n, F::Left));
        if left != 0 && left == literal_kind_of_plus(tree, tree.child(n, F::Right)) {
            return left;
        }
    }
    0
}

/// `binaryOperandNeedsParentheses`
fn binary_operand(tree: &Tree, op: u16, operand: NodeId, left_side: bool, left: NodeId) -> bool {
    let emitted = skip_partial(tree, operand);
    if tree.kind(emitted) == k::PARENTHESIZED_EXPRESSION {
        return false;
    }
    if tree.kind(emitted) == k::BINARY_EXPRESSION {
        let other = operator(tree, emitted);
        let mixes = |a: u16, b: u16| a == k::QUESTION_QUESTION_TOKEN && (b == k::AMPERSAND_AMPERSAND_TOKEN || b == k::BAR_BAR_TOKEN);
        if mixes(op, other) || mixes(other, op) {
            return true;
        }
    }
    let own = precedence(k::BINARY_EXPRESSION, op, false);
    let associative = right_associative(k::BINARY_EXPRESSION, op, false);
    if !left_side && tree.kind(operand) == k::ARROW_FUNCTION && own > 3 {
        return true;
    }
    match expression_precedence(tree, emitted).cmp(&own) {
        std::cmp::Ordering::Less => !(!left_side && associative && tree.kind(operand) == k::YIELD_EXPRESSION),
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => {
            if left_side {
                return associative;
            }
            if tree.kind(emitted) == k::BINARY_EXPRESSION && operator(tree, emitted) == op {
                if matches!(op, k::ASTERISK_TOKEN | k::BAR_TOKEN | k::AMPERSAND_TOKEN | k::CARET_TOKEN | k::COMMA_TOKEN) {
                    return false;
                }
                if op == k::PLUS_TOKEN {
                    let kind = if left != 0 { literal_kind_of_plus(tree, left) } else { 0 };
                    if kind != 0 && kind == literal_kind_of_plus(tree, emitted) {
                        return false;
                    }
                }
            }
            let arguments = tree.kind(emitted) == k::NEW_EXPRESSION && tree.list(emitted, F::Arguments).is_some();
            !right_associative(tree.kind(emitted), operator(tree, emitted), arguments)
        }
    }
}

fn leftmost(tree: &Tree, mut n: NodeId, stop_at_calls: bool) -> NodeId {
    loop {
        n = match tree.kind(n) {
            k::POSTFIX_UNARY_EXPRESSION => tree.child(n, F::Operand),
            k::BINARY_EXPRESSION => tree.child(n, F::Left),
            k::CONDITIONAL_EXPRESSION => tree.child(n, F::Condition),
            k::TAGGED_TEMPLATE_EXPRESSION => tree.child(n, F::Tag),
            k::CALL_EXPRESSION if stop_at_calls => return n,
            k::CALL_EXPRESSION | k::AS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION
            | k::NON_NULL_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION | k::SATISFIES_EXPRESSION => tree.child(n, F::Expression),
            _ => return n,
        };
    }
}

fn is_left_hand_side(kind: u16) -> bool {
    matches!(
        kind,
        k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::NEW_EXPRESSION | k::CALL_EXPRESSION | k::JSX_ELEMENT
            | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_FRAGMENT | k::TAGGED_TEMPLATE_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION
            | k::PARENTHESIZED_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION | k::CLASS_EXPRESSION | k::FUNCTION_EXPRESSION
            | k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::REGULAR_EXPRESSION_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL
            | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_EXPRESSION | k::FALSE_KEYWORD | k::NULL_KEYWORD
            | k::THIS_KEYWORD | k::TRUE_KEYWORD | k::SUPER_KEYWORD | k::NON_NULL_EXPRESSION | k::EXPRESSION_WITH_TYPE_ARGUMENTS
            | k::META_PROPERTY | k::IMPORT_KEYWORD | k::MISSING_DECLARATION
    )
}

fn is_unary(kind: u16) -> bool {
    matches!(
        kind,
        k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION | k::DELETE_EXPRESSION | k::TYPE_OF_EXPRESSION
            | k::VOID_EXPRESSION | k::AWAIT_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION
    ) || is_left_hand_side(kind)
}

fn is_comma_sequence(tree: &Tree, n: NodeId) -> bool {
    tree.kind(n) == k::COMMA_LIST_EXPRESSION || tree.kind(n) == k::BINARY_EXPRESSION && operator(tree, n) == k::COMMA_TOKEN
}

fn needs_left_side_of_access(tree: &Tree, n: NodeId) -> bool {
    let emitted = skip_partial(tree, n);
    let kind = tree.kind(emitted);
    !(is_left_hand_side(kind)
        && (kind != k::NEW_EXPRESSION || tree.list(emitted, F::Arguments).is_some())
        && tree.flags(emitted) & flags::OPTIONAL_CHAIN == 0)
}

/// Whether `n` is put in parentheses where `place` says it is written.
pub fn needs_parentheses(tree: &Tree, n: NodeId, place: Paren) -> bool {
    let kind = tree.kind(n);
    let union_or_intersection = matches!(kind, k::UNION_TYPE | k::INTERSECTION_TYPE);
    let function_or_conditional = matches!(kind, k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE);
    match place {
        Paren::None => false,
        Paren::LeftSideOfAccess => needs_left_side_of_access(tree, n),
        Paren::ExpressionOfNew => {
            let left = leftmost(tree, n, true);
            match tree.kind(left) {
                k::CALL_EXPRESSION => true,
                k::NEW_EXPRESSION => tree.list(left, F::Arguments).is_none(),
                _ => needs_left_side_of_access(tree, n),
            }
        }
        Paren::PostfixOperand => !is_left_hand_side(kind),
        Paren::PrefixOperand => !is_unary(kind),
        Paren::DisallowedComma => expression_precedence(tree, skip_partial(tree, n)) <= 0,
        Paren::LeftOfBinary(op) => binary_operand(tree, op, n, true, 0),
        Paren::RightOfBinary(op, left) => binary_operand(tree, op, n, false, left),
        Paren::ComputedPropertyName => is_comma_sequence(tree, n),
        Paren::ConditionOfConditional => expression_precedence(tree, skip_partial(tree, n)) <= 4,
        Paren::BranchOfConditional => is_comma_sequence(tree, skip_partial(tree, n)),
        Paren::ExportDefault => {
            let check = skip_partial(tree, n);
            is_comma_sequence(tree, check)
                || matches!(tree.kind(leftmost(tree, check, false)), k::CLASS_EXPRESSION | k::FUNCTION_EXPRESSION)
        }
        Paren::ExpressionStatement => {
            matches!(
                tree.kind(leftmost(tree, skip_partial(tree, n), false)),
                k::OBJECT_LITERAL_EXPRESSION | k::FUNCTION_EXPRESSION
            )
        }
        Paren::ConciseBody => {
            kind != k::BLOCK && (is_comma_sequence(tree, n) || tree.kind(leftmost(tree, n, false)) == k::OBJECT_LITERAL_EXPRESSION)
        }
        Paren::CheckType => function_or_conditional,
        Paren::ExtendsType => kind == k::CONDITIONAL_TYPE,
        Paren::UnionConstituent => union_or_intersection || function_or_conditional,
        Paren::IntersectionConstituent => union_or_intersection || function_or_conditional,
        Paren::TypeOperand => union_or_intersection || function_or_conditional,
        Paren::ReadonlyOperand => kind == k::TYPE_OPERATOR || union_or_intersection || function_or_conditional,
        Paren::PostfixTypeOperand => {
            matches!(kind, k::INFER_TYPE | k::TYPE_OPERATOR | k::TYPE_QUERY) || union_or_intersection || function_or_conditional
        }
        Paren::OptionalElement => false,
    }
}

/// Whether the parentheses take the range of what they hold, and with it its comments.
pub fn takes_range(place: Paren) -> bool {
    matches!(
        place,
        Paren::LeftSideOfAccess
            | Paren::ExpressionOfNew
            | Paren::PrefixOperand
            | Paren::PostfixOperand
            | Paren::DisallowedComma
            | Paren::ExpressionStatement
            | Paren::ConciseBody
    )
}
