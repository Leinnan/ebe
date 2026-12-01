// A small scripting language: its programs are split into tokens, parsed, printed back and
// run. One project of a dozen packages that depend on each other.

#![allow(dead_code)]

mod ast;
mod builtins;
mod diag;
mod eval;
mod lexer;
mod parser;
mod pretty;
mod samples;
mod scope;
mod token;
mod value;

use diag::Error;
use eval::Machine;
use lexer::tokenize;
use parser::parse;
use pretty::{measure, render};
use samples::{Sample, all};

fn checksum(text: &str) -> u64 {
    let mut sum: u64 = 1469598103934665603;
    for b in text.bytes() {
        sum = (sum ^ (b as u64)).wrapping_mul(1099511628211);
    }
    sum
}

/// Take one sample through every stage; the number of statements it executed.
fn run_sample(sample: &Sample) -> Result<i64, Error> {
    let source = sample.lines.join("\n");
    let tokens = tokenize(source.as_str())?;
    let token_count = tokens.len();
    let ast = parse(tokens)?;
    let stats = measure(&ast);
    let text = render(&ast);
    println!(
        "   {} tokens, {} statements, {} expressions, {} calls, depth {}",
        token_count,
        stats.stmts,
        stats.exprs,
        stats.calls,
        stats.deepest
    );
    println!("   printed back as {} bytes, checksum {:x}", text.len(), checksum(text.as_str()));
    let mut machine = Machine::new();
    let result = machine.run(&ast);
    for i in 0..machine.output.len() {
        println!("   > {}", machine.output[i]);
    }
    result?;
    Ok(machine.steps)
}

fn main() {
    let samples = all();
    let mut steps: i64 = 0;
    let mut failed = 0;
    for i in 0..samples.len() {
        println!("== {}", samples[i].name);
        match run_sample(&samples[i]) {
            Ok(count) => {
                steps += count;
            }
            Err(error) => {
                failed += 1;
                println!("   {}", error.describe());
            }
        }
    }
    println!("{} samples, {} failed, {} statements executed", samples.len(), failed, steps);
}
