use std::time::Duration;

mod net;
mod sweep;
mod trade;
mod tree;

pub use sweep::{start, trigger};
pub use tree::{TreeGraph, load_graph, resolve_ascendancy, resolve_passive};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Superseded,
    Limited(Duration),
    Offline,
    Failed,
}

pub type Step<T> = Result<T, Halt>;

const MAX_NAME_CHARS: usize = 128;

pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.contains("..")
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}
