//! Sequence comparison and three-way merging.

pub mod diffutil;
pub mod merge;
pub mod myers;

/// Python slice semantics for `seq[lo..hi]` with non-negative bounds: clamp, never panic.
pub(crate) fn slice<T>(seq: &[T], lo: i64, hi: i64) -> &[T] {
    let clamp = |v: i64| v.clamp(0, seq.len() as i64) as usize;
    let (lo, hi) = (clamp(lo), clamp(hi));
    &seq[lo..hi.max(lo)]
}
