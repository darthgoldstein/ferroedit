//! TypeScript's `fixCannotFindModule` quick fix, as far as the worker's host reaches it: it names
//! no known type packages, so only Node's own modules have one, `@types/node`.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;

use super::code_fixes::{description, units, CodeFix, Fixes};
use super::Checker;

/// `unprefixedNodeCoreModuleList` and the modules that are only reached with `node:`.
const NODE: &str = "assert assert/strict async_hooks buffer child_process cluster console constants crypto dgram \
    diagnostics_channel dns dns/promises domain events fs fs/promises http http2 https inspector inspector/promises module \
    net os path path/posix path/win32 perf_hooks process punycode querystring readline readline/promises repl stream \
    stream/consumers stream/promises stream/web string_decoder sys test/mock_loader timers timers/promises tls trace_events tty url util \
    util/types v8 vm wasi worker_threads zlib";

impl<'p> Checker<'p> {
    pub(crate) fn fix_cannot_find_module(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start).node;
        if token.is_none() || self.kind(token) != k::STRING_LITERAL {
            return;
        }
        let name = String::from_utf16_lossy(self.text_u16(token));
        if name.starts_with('.') || name.starts_with('/') {
            return;
        }
        // `parsePackageName`: a scope and a name, or a name.
        let parts = if name.starts_with('@') { 2 } else { 1 };
        let package = name.split('/').take(parts).collect::<Vec<_>>().join("/");
        let core = NODE.split_whitespace().any(|m| m == package || format!("node:{m}") == package)
            || ["node:sea", "node:sqlite", "node:test", "node:test/reporters"].contains(&package.as_str());
        if !core {
            return;
        }
        out.push(CodeFix {
            fix_name: "fixCannotFindModule",
            description: description(d::Install_0, &[&units("@types/node")]),
            changes: Vec::new(),
            install: Some((self.program.files[fixes.file as usize].file_name.clone(), "@types/node")),
        });
    }
}
