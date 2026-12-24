//! When tabs that nobody looks at rest. Each step gives back more: hidden
//! pages stop drawing at once, then their scripts stop (later, if they seem to
//! be doing something), then they are closed and only the address stays until the
//! tab is opened again.

use std::time::Duration;

const ASK: Duration = Duration::from_secs(20);
/// For what may be sending a file, or be a chat that notifies.
const SUSPEND: Duration = Duration::from_secs(5 * 60);
const UNLOAD: Duration = Duration::from_secs(15 * 60);
/// How often to look again at a tab that could not rest, as it plays sound.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Ask the page what it is doing; if nothing, it can be suspended.
    Ask,
    Suspend,
    Unload,
    /// Nothing until then.
    Wait(Duration),
    /// Nothing more to do while it is hidden.
    Never,
}

/// What was already done to a hidden tab.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rest {
    #[default]
    Awake,
    Asked,
    Suspended,
}

#[derive(Debug, Clone, Copy)]
pub struct Hidden {
    pub since: Duration,
    pub rest: Rest,
    pub audible: bool,
    /// Has something typed, or is receiving a file: it is not closed.
    pub keep: bool,
}

pub fn next(h: Hidden) -> Step {
    if h.audible {
        return Step::Wait(h.since + AGAIN);
    }
    if h.since >= UNLOAD && !h.keep {
        return Step::Unload;
    }
    let (step, at) = match h.rest {
        _ if h.since >= SUSPEND && h.rest < Rest::Suspended => (Step::Suspend, SUSPEND),
        Rest::Awake => (Step::Ask, ASK),
        Rest::Asked => (Step::Suspend, SUSPEND),
        Rest::Suspended if h.keep => return Step::Never,
        Rest::Suspended => (Step::Unload, UNLOAD),
    };
    if h.since >= at {
        step
    } else {
        Step::Wait(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps() {
        let at = |s, rest, audible, keep| {
            next(Hidden {
                since: Duration::from_secs(s),
                rest,
                audible,
                keep,
            })
        };
        use Rest::*;
        assert_eq!(at(0, Awake, false, false), Step::Wait(ASK));
        assert_eq!(at(20, Awake, false, false), Step::Ask);
        assert_eq!(at(20, Asked, false, false), Step::Wait(SUSPEND));
        assert_eq!(at(300, Awake, false, false), Step::Suspend);
        assert_eq!(at(300, Asked, false, true), Step::Suspend);
        assert_eq!(at(300, Suspended, false, false), Step::Wait(UNLOAD));
        assert_eq!(at(900, Suspended, false, false), Step::Unload);
        assert_eq!(at(900, Suspended, false, true), Step::Never);
        let later = Step::Wait(Duration::from_secs(9999) + AGAIN);
        assert_eq!(at(9999, Awake, true, false), later);
    }
}
