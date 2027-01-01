#![no_std]

extern crate alloc;

mod class;
mod compile;
mod parse;
mod run;

pub use run::Match;

use alloc::vec::Vec;

use compile::Program;

pub const MAX_GROUPS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadPattern,
    BadBracket,
    BadClass,
    BadEscape,
    BadBackref,
    UnbalancedParen,
    UnbalancedBracket,
    UnbalancedBrace,
    BadBrace,
    BadRepeat,
    TooComplex,
    TooManySteps,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Syntax {
    pub extended: bool,
    pub ignore_case: bool,
    pub newline: bool,
    pub literal: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub not_bol: bool,
    pub not_eol: bool,
}

#[derive(Clone, Debug)]
pub struct Regex {
    program: Program,
    groups: usize,
}

impl Regex {
    pub fn new(pattern: &[u8], syntax: Syntax) -> Result<Self, Error> {
        let (tree, groups) = parse::parse(pattern, syntax)?;
        let program = compile::compile(&tree, syntax)?;
        Ok(Self { program, groups })
    }

    pub const fn groups(&self) -> usize {
        self.groups
    }

    pub fn find(&self, text: &[u8], options: Options) -> Result<Option<Vec<Option<Match>>>, Error> {
        run::find(&self.program, self.groups, self.groups, text, options)
    }

    pub fn find_groups(
        &self,
        text: &[u8],
        wanted: usize,
        options: Options,
    ) -> Result<Option<Vec<Option<Match>>>, Error> {
        run::find(&self.program, self.groups, wanted, text, options)
    }

    pub fn is_match(&self, text: &[u8]) -> Result<bool, Error> {
        Ok(self.find(text, Options::default())?.is_some())
    }
}
