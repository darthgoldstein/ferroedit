//! A feature's provider requests, for the JavaScript that calls the
//! providers: it holds each request's token source and cancels it.

use ferroedit_core::requests::{Kind, Requests};
use js_sys::{Function, Reflect};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// `source.cancel()`.
fn cancel(source: Option<JsValue>) {
    let Some(source) = source else { return };
    if let Ok(method) = Reflect::get(&source, &JsValue::from_str("cancel")) {
        if let Some(method) = method.dyn_ref::<Function>() {
            // A listener that throws is its own problem.
            let _ = method.call0(&source);
        }
    }
}

#[wasm_bindgen]
pub struct ProviderRequests {
    requests: RefCell<Requests<JsValue>>,
}

#[wasm_bindgen]
impl ProviderRequests {
    /// `kind` is `latest`, `latestKept` or `overlapping`.
    #[wasm_bindgen(constructor)]
    pub fn new(kind: &str) -> ProviderRequests {
        let kind = match kind {
            "latestKept" => Kind::LatestKept,
            "overlapping" => Kind::Overlapping,
            _ => Kind::Latest,
        };
        ProviderRequests { requests: RefCell::new(Requests::new(kind)) }
    }

    /// Starts the request whose token `source` is. Returns its ticket.
    pub fn begin(&self, source: JsValue) -> u32 {
        // The borrow ends before the listeners run: they may come back.
        let (ticket, older) = self.requests.borrow_mut().begin(source);
        cancel(older);
        ticket
    }

    pub fn stop(&self) {
        let held = self.requests.borrow_mut().stop();
        cancel(held);
    }

    pub fn held(&self) -> bool {
        self.requests.borrow().held()
    }

    pub fn release(&self) {
        self.requests.borrow_mut().release();
    }

    pub fn wanted(&self, ticket: u32) -> bool {
        self.requests.borrow().wanted(ticket)
    }

    pub fn finish(&self, ticket: u32) -> bool {
        self.requests.borrow_mut().finish(ticket)
    }
}
