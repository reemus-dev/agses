use std::io::Write;

use clap::Args;

use super::Failure;

#[derive(Args)]
pub struct Arguments {}

pub fn run(_arguments: &Arguments, _out: &mut impl Write) -> Result<(), Failure> {
    Err(Failure::new("not ported yet"))
}
