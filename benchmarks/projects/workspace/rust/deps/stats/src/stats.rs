// Whole-number statistics. The library every other part of the project builds on.

// bench:api

pub fn sum(values: &Vec<i64>) -> i64 {
    let mut total: i64 = 0;
    for i in 0..values.len() {
        total += values[i];
    }
    total
}

/// The mean in thousandths, rounded towards zero; zero when there are no values.
pub fn mean_milli(values: &Vec<i64>) -> i64 {
    if values.is_empty() {
        return 0;
    }
    sum(values) * 1000 / (values.len() as i64)
}

pub fn sorted(values: &Vec<i64>) -> Vec<i64> {
    let mut copy = values.clone();
    copy.sort();
    copy
}

/// The middle value, or the lower of the two middle ones; zero when there are no values.
pub fn median(values: &Vec<i64>) -> i64 {
    if values.is_empty() {
        return 0;
    }
    let ordered = sorted(values);
    ordered[(ordered.len() - 1) / 2]
}

pub struct Spread {
    pub low: i64,
    pub high: i64,
}

pub fn spread(values: &Vec<i64>) -> Option<Spread> {
    if values.is_empty() {
        return None;
    }
    let mut low = values[0];
    let mut high = values[0];
    for i in 1..values.len() {
        if values[i] < low {
            low = values[i];
        }
        if values[i] > high {
            high = values[i];
        }
    }
    Some(Spread { low: low, high: high })
}

/// How many values fall into each of `buckets` ranges of equal width.
pub fn histogram(values: &Vec<i64>, buckets: usize) -> Vec<i64> {
    let mut counts: Vec<i64> = Vec::new();
    for _i in 0..buckets {
        counts.push(0);
    }
    let range = match spread(values) {
        Some(range) => range,
        None => return counts,
    };
    let width = (range.high - range.low) / (buckets as i64) + 1;
    for i in 0..values.len() {
        let slot = ((values[i] - range.low) / width) as usize;
        counts[slot] += 1;
    }
    counts
}

/// Position of the item whose key is largest; the first one when several are.
pub fn best<T>(items: &Vec<T>, key: impl Fn(&T) -> i64) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let mut at = 0;
    let mut top = key(&items[0]);
    for i in 1..items.len() {
        let candidate = key(&items[i]);
        if candidate > top {
            top = candidate;
            at = i;
        }
    }
    Some(at)
}
