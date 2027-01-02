//! Which provider request is still wanted, and which token gets
//! cancelled: the rules Monaco keeps in its cancellable-promise fields.

use std::collections::BTreeSet;

/// How a feature treats the requests it has already started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A new request cancels the older one, and an answered request
    /// can no longer be cancelled (folding, code lens, highlights).
    Latest,
    /// As `Latest`, but the token lives on after the answer, until the
    /// next request or a stop (inlay hints).
    LatestKept,
    /// A new request leaves the older one running, and any answer
    /// empties the slot a stop would cancel (links, colors).
    Overlapping,
}

#[derive(Debug)]
struct Held<T> {
    ticket: u32,
    handle: T,
    answered: bool,
}

/// One feature's requests. `T` is what cancels a request.
#[derive(Debug)]
pub struct Requests<T> {
    kind: Kind,
    last: u32,
    held: Option<Held<T>>,
    /// Cancelled requests that have not answered yet.
    cancelled: BTreeSet<u32>,
}

impl<T> Requests<T> {
    pub fn new(kind: Kind) -> Self {
        Self { kind, last: 0, held: None, cancelled: BTreeSet::new() }
    }

    /// Starts a request. Returns its ticket, and the handle of an older
    /// request to cancel now.
    pub fn begin(&mut self, handle: T) -> (u32, Option<T>) {
        let older = match self.kind {
            Kind::Overlapping => {
                self.held = None;
                None
            }
            Kind::Latest | Kind::LatestKept => self.stop(),
        };
        self.last = self.last.wrapping_add(1);
        self.held = Some(Held { ticket: self.last, handle, answered: false });
        (self.last, older)
    }

    /// Empties the slot, cancelling its request: returns the handle.
    pub fn stop(&mut self) -> Option<T> {
        let held = self.held.take()?;
        if !held.answered {
            self.cancelled.insert(held.ticket);
        } else if self.kind != Kind::LatestKept {
            return None;
        }
        Some(held.handle)
    }

    /// Whether the slot holds a request, answered or not.
    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    /// Empties the slot and cancels nothing: the answer has been used.
    pub fn release(&mut self) {
        self.held = None;
    }

    /// Whether what `ticket` is answering with is still wanted.
    pub fn wanted(&self, ticket: u32) -> bool {
        !self.cancelled.contains(&ticket)
    }

    /// `ticket` has answered. Returns whether the answer is wanted.
    pub fn finish(&mut self, ticket: u32) -> bool {
        let wanted = !self.cancelled.remove(&ticket);
        if self.kind == Kind::Overlapping {
            self.held = None;
        } else if let Some(held) = self.held.as_mut().filter(|held| held.ticket == ticket) {
            held.answered = true;
        }
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_cancels_the_older_request() {
        let mut requests = Requests::new(Kind::Latest);
        let (first, older) = requests.begin('a');
        assert_eq!(older, None);
        let (second, older) = requests.begin('b');
        assert_eq!(older, Some('a'));
        assert!(!requests.finish(first));
        assert!(requests.finish(second));
        // Answered: nothing left to cancel.
        assert_eq!(requests.stop(), None);
    }

    #[test]
    fn a_kept_token_is_cancelled_after_its_answer() {
        let mut requests = Requests::new(Kind::LatestKept);
        let (first, _) = requests.begin('a');
        assert!(requests.finish(first));
        assert_eq!(requests.stop(), Some('a'));
        assert!(requests.wanted(first));
    }

    #[test]
    fn overlapping_requests_are_only_cancelled_by_a_stop() {
        let mut requests = Requests::new(Kind::Overlapping);
        let (first, _) = requests.begin('a');
        let (second, older) = requests.begin('b');
        assert_eq!(older, None);
        // The first answer empties the slot, so a stop after it
        // cancels nothing, as in Monaco.
        assert!(requests.finish(first));
        assert_eq!(requests.stop(), None);
        assert!(requests.finish(second));
        let (third, _) = requests.begin('c');
        assert_eq!(requests.stop(), Some('c'));
        assert!(!requests.finish(third));
    }
}
