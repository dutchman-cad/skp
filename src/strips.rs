//! Which of many spans overlap another one, without looking at all of them. The sides of a face
//! with many corners are compared by where they lie across the way they are swept.

/// How many strips wide the spans may be, on average. More strips tell more of them apart, and take
/// more memory.
const WIDE: f64 = 2.0;

/// What it takes to look into a strip, beside looking at a span in it.
const STRIP: usize = 8;

/// Spans, in the order they were given, by the strips of equal width that each reaches into.
pub(crate) struct Strips {
    spans: Vec<(f64, f64)>,
    low: f64,
    /// Strips for each unit of length.
    dense: f64,
    /// Where the spans of each strip start in `inside`, and where those of the last one end.
    starts: Vec<usize>,
    /// The places of the spans of each strip, in order.
    inside: Vec<usize>,
}

impl Strips {
    /// Nothing when strips can't tell the spans apart: all are in one place, each reaches over most
    /// of the others, or one has an end that is no number.
    pub(crate) fn new(spans: Vec<(f64, f64)>) -> Option<Strips> {
        if !spans.iter().all(|(a, b)| a.is_finite() && b.is_finite()) {
            return None;
        }
        let low = spans
            .iter()
            .map(|span| span.0)
            .fold(f64::INFINITY, f64::min);
        let high = spans.iter().map(|span| span.1);
        let width = high.fold(f64::NEG_INFINITY, f64::max) - low;
        let total: f64 = spans.iter().map(|(low, high)| high - low).sum();
        // So many that a span is in few of them, taken over all: together the spans are in no more
        // than four times as many places as there are spans.
        let most = spans.len() as f64;
        let count = (WIDE * most * (width / total)).min(most);
        let dense = count.floor() / width;
        // Spans that all reach from end to end get two strips, which tell nothing.
        let useful = count >= 3.0 && dense.is_finite() && dense > 0.0;
        if !useful {
            return None;
        }
        let mut strips = Strips {
            spans,
            low,
            dense,
            starts: vec![0; count as usize + 1],
            inside: Vec::new(),
        };
        strips.fill();
        Some(strips)
    }

    fn fill(&mut self) {
        // How many spans each strip has, then where they start, and then the spans themselves.
        let mut next = vec![0_usize; self.count()];
        for &(low, high) in &self.spans {
            let reached = next.get_mut(self.strip(low)..=self.strip(high));
            reached.into_iter().flatten().for_each(|size| *size += 1);
        }
        let mut sum = 0;
        for (start, size) in self.starts.iter_mut().zip(&mut next) {
            *start = sum;
            sum += std::mem::replace(size, sum);
        }
        if let Some(end) = self.starts.last_mut() {
            *end = sum;
        }
        let mut inside = vec![0; sum];
        for (place, &(low, high)) in self.spans.iter().enumerate() {
            let reached = next.get_mut(self.strip(low)..=self.strip(high));
            for at in reached.into_iter().flatten() {
                if let Some(slot) = inside.get_mut(*at) {
                    *slot = place;
                }
                *at += 1;
            }
        }
        self.inside = inside;
    }

    fn count(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// The strip a value is in, the first or the last one for a value beside them all. A larger
    /// value is never in an earlier strip, however the product is rounded.
    fn strip(&self, value: f64) -> usize {
        // Below zero, this gives zero.
        let strip = ((value - self.low) * self.dense) as usize;
        strip.min(self.count().saturating_sub(1))
    }

    /// The spans that reach into one strip, by their places, in order.
    fn within(&self, strip: usize) -> &[usize] {
        let ends = self.starts.get(strip).zip(self.starts.get(strip + 1));
        let found = ends.and_then(|(&from, &to)| self.inside.get(from..to));
        found.unwrap_or_default()
    }

    /// Every span that reaches over this value, and some that don't.
    pub(crate) fn around(&self, value: f64) -> &[usize] {
        self.within(self.strip(value))
    }

    /// Puts the places in `among` of the spans that overlap the one from `low` to `high` in
    /// `found`, in order. Spans that only touch overlap. False when this would take longer than to
    /// look at all of `among`, and then `found` is not complete.
    pub(crate) fn overlapping(
        &self,
        (low, high): (f64, f64),
        among: std::ops::Range<usize>,
        found: &mut Vec<usize>,
    ) -> bool {
        found.clear();
        let mut left = among.len();
        let (first, last) = (self.strip(low), self.strip(high));
        for strip in first..=last {
            let Some(rest) = left.checked_sub(STRIP) else {
                return false;
            };
            left = rest;
            let within = self.within(strip);
            let from = within.partition_point(|&place| place < among.start);
            for &place in within.iter().skip(from) {
                if place >= among.end {
                    break;
                }
                let Some(rest) = left.checked_sub(1) else {
                    return false;
                };
                left = rest;
                let Some(&(from, to)) = self.spans.get(place) else {
                    continue;
                };
                // Taken in the first strip that both reach into, and not again in the next.
                if from <= high && to >= low && self.strip(from).max(first) == strip {
                    found.push(place);
                }
            }
        }
        found.sort_unstable();
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Numbers that look random and are the same each time.
    fn below(state: &mut u64, count: usize) -> usize {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 33) as usize % count
    }

    /// Up to 300 spans on a coarse grid, so that many only touch, most of them short.
    fn random_spans(state: &mut u64) -> Vec<(f64, f64)> {
        let (count, wide) = (1 + below(state, 300), 1 + below(state, 400));
        let scale = [1.0, 0.1, 1e-9, 1e12][below(state, 4)];
        let spans = (0..count).map(|_| {
            let long = [0, 1, 1, 2, 5, wide][below(state, 6)];
            let from = below(state, wide) as f64 - 100.0;
            (from * scale, (from + long as f64) * scale)
        });
        spans.collect()
    }

    #[test]
    fn the_spans_found_are_those_found_by_looking_at_all() {
        let mut state = 5;
        let (mut told, mut left, mut found) = (0, 0, Vec::new());
        for _ in 0..3000 {
            let spans = random_spans(&mut state);
            let Some(strips) = Strips::new(spans.clone()) else {
                continue;
            };
            assert!(strips.inside.len() <= 4 * spans.len());
            for _ in 0..20 {
                let (low, high) = random_spans(&mut state)[0];
                let from = below(&mut state, spans.len());
                let among = from..from + below(&mut state, spans.len() - from + 1);
                let wanted = among.clone().filter(|&place| {
                    let (from, to) = spans[place];
                    from <= high && to >= low
                });
                let wanted: Vec<usize> = wanted.collect();
                if strips.overlapping((low, high), among, &mut found) {
                    assert_eq!(found, wanted);
                    told += 1;
                } else {
                    left += 1;
                }
                let around = strips.around(low);
                let over = |&place: &usize| spans[place].0 <= low && spans[place].1 >= low;
                assert!((0..spans.len()).filter(over).all(|p| around.contains(&p)));
            }
        }
        assert!(told > 1000 && left > 1000, "{told} {left}");
    }

    #[test]
    fn spans_that_strips_cannot_tell_apart_have_none() {
        for spans in [
            vec![],
            vec![(0.0, 1.0)],
            vec![(3.0, 3.0); 50],
            vec![(0.0, 9.0); 50],
            vec![(0.0, 1.0), (f64::NAN, 2.0), (4.0, 5.0)],
            vec![(0.0, 1.0), (2.0, f64::INFINITY), (4.0, 5.0)],
            vec![(-f64::MAX, -f64::MAX), (f64::MAX, f64::MAX)],
        ] {
            assert!(Strips::new(spans.clone()).is_none(), "{spans:?}");
        }
        // Without any length, but apart.
        let points = (0..50).map(|i| (f64::from(i), f64::from(i)));
        assert!(Strips::new(points.collect()).is_some());
    }
}
