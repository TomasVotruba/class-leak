//! Finds classes that are declared but never used, same as `vendor/bin/class-leak check`.

pub mod cli;
pub mod filter;
pub mod finder;
pub mod hierarchy;
pub mod php;
pub mod report;
pub mod runner;
