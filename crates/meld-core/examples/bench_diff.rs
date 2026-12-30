//! `bench_diff <file a> <file b>`: time and memory of comparing two files.
use meld_core::line::LineKey;
use meld_core::matchers::myers::line_differences;
use std::time::Instant;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let read = |p: &str| -> Vec<LineKey> {
        std::fs::read_to_string(p).unwrap().split('\n').map(LineKey::new).collect()
    };
    let start = Instant::now();
    let (a, b) = (read(&args[1]), read(&args[2]));
    let keyed = start.elapsed();
    let diffs = line_differences(&a, &b, &|| true).unwrap();
    println!("lines {} keys {keyed:?} total {:?} chunks {}", a.len(), start.elapsed(), diffs.len());
}
