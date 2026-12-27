//! What is not ported yet. Each call panics with its name, so the oracle runs say what to port next.

use ferroedit_ts_syntax::ast::Atom;
use ferroedit_ts_syntax::diagnostic::Message;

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
    check_synthetic_expression(Node) -> TypeId;
}
