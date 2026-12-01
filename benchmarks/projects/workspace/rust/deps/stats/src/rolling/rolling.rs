/// The mean, in thousandths, of every run of `width` consecutive values.
pub fn means(values: &Vec<i64>, width: usize) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    if width == 0 || values.len() < width {
        return out;
    }
    let mut window: i64 = 0;
    for i in 0..values.len() {
        window += values[i];
        if i >= width {
            window -= values[i - width];
        }
        if i + 1 >= width {
            out.push(window * 1000 / (width as i64));
        }
    }
    out
}

/// Length of the longest run in which every value is larger than the one before it.
pub fn longest_rise(values: &Vec<i64>) -> usize {
    let mut best = 0;
    let mut current = 0;
    for i in 0..values.len() {
        if i > 0 && values[i] > values[i - 1] {
            current += 1;
        } else {
            current = 1;
        }
        if current > best {
            best = current;
        }
    }
    best
}

/// Counts how often each distinct item was added, in the order they first appeared.
pub struct Tally<T> {
    items: Vec<T>,
    counts: Vec<i64>,
}

impl<T: PartialEq> Tally<T> {
    pub fn new() -> Tally<T> {
        Tally { items: Vec::new(), counts: Vec::new() }
    }

    pub fn add(&mut self, item: T) {
        for i in 0..self.items.len() {
            if self.items[i] == item {
                self.counts[i] += 1;
                return;
            }
        }
        self.items.push(item);
        self.counts.push(1);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn item(&self, index: usize) -> &T {
        &self.items[index]
    }

    pub fn count(&self, index: usize) -> i64 {
        self.counts[index]
    }

    pub fn count_of(&self, item: &T) -> i64 {
        for i in 0..self.items.len() {
            if self.items[i] == *item {
                return self.counts[i];
            }
        }
        0
    }
}
