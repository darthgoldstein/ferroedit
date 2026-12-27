//! What is not ported yet. Each call panics with its name, so the oracle runs say what to port next.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostic::Message;

use super::data::*;
use super::Checker;
use crate::diagnostics::MessageChain;

macro_rules! stubs {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        impl<'p> Checker<'p> {
            $(
                #[allow(clippy::too_many_arguments)]
                pub(crate) fn $name(&mut self, $(_: $arg),*) $(-> $ret)? {
                    self.unported(stringify!($name))
                }
            )*
        }
    };
}

stubs! {
    get_type_for_declaration_from_js_doc_comment(Node) -> Option<TypeId>;
    check_synthetic_expression(Node) -> TypeId;
    is_js_doc_optional_parameter(Node) -> bool;
    is_js_doc_optional_property_like_tag(Node) -> bool;
}
