//! What every command layer shares: the rows readers return, session matching,
//! the flags that select entries, and output that no command defines.

pub mod contract;
pub mod output;
pub mod resolve;
pub mod select;
