// Counts the words of a generated text and prints the most frequent ones: one file that
// leans on the collections and strings of the standard library.
#![allow(dead_code)]

use std::collections::HashMap;

// bench:api

const WORDS: usize = 4000;
const LINE: usize = 12;
const TOP: usize = 8;

struct Lcg {
    state: u64,
}

impl Lcg {
    fn new(seed: u64) -> Lcg {
        Lcg { state: seed }
    }

    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.state >> 33
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % (bound as u64)) as usize
    }
}

struct Count {
    word: String,
    count: i64,
}

struct Summary {
    words: i64,
    distinct: usize,
    letters: i64,
    longest: String,
}

fn syllables() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for part in ["ka", "to", "mi", "ren", "sol", "va", "qu", "eth", "or", "lin", "da", "pe"] {
        out.push(part);
    }
    out
}

fn make_word(rng: &mut Lcg, parts: &Vec<&'static str>) -> String {
    let mut word = String::new();
    let count = 1 + rng.below(3);
    for _i in 0..count {
        word.push_str(parts[rng.below(parts.len())]);
    }
    word
}

fn decorate(word: String, roll: usize) -> String {
    match roll {
        0 => format!("{}.", word),
        1 => format!("{},", word),
        2 => word.to_uppercase(),
        3 => format!("({})", word),
        _ => word,
    }
}

fn make_text(rng: &mut Lcg, words: usize) -> String {
    let parts = syllables();
    let mut text = String::new();
    for i in 0..words {
        let word = make_word(rng, &parts);
        let roll = rng.below(12);
        text.push_str(decorate(word, roll).as_str());
        if (i + 1) % LINE == 0 {
            text.push('\n');
        } else {
            text.push(' ');
        }
    }
    text
}

fn is_upper(b: u8) -> bool {
    b >= 65 && b <= 90
}

fn is_lower(b: u8) -> bool {
    b >= 97 && b <= 122
}

fn clean(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.bytes() {
        if is_lower(b) {
            out.push(b as char);
        } else if is_upper(b) {
            out.push((b + 32) as char);
        }
    }
    out
}

fn tokenize(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for line in text.lines() {
        for raw in line.split_whitespace() {
            let word = clean(raw);
            if !word.is_empty() {
                words.push(word);
            }
        }
    }
    words
}

fn count_words(words: &Vec<String>) -> HashMap<String, i64> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for i in 0..words.len() {
        let slot = counts.entry(words[i].clone()).or_insert(0);
        *slot += 1;
    }
    counts
}

fn rank(counts: &HashMap<String, i64>) -> Vec<Count> {
    let mut ranked: Vec<Count> = Vec::new();
    for (key, value) in counts {
        ranked.push(Count { word: key.clone(), count: *value });
    }
    ranked.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.as_str().cmp(b.word.as_str())));
    ranked
}

fn summarize(words: &Vec<String>, ranked: &Vec<Count>) -> Summary {
    let mut letters: i64 = 0;
    let mut longest = String::new();
    for i in 0..words.len() {
        let word = &words[i];
        letters += word.len() as i64;
        if word.len() > longest.len() || (word.len() == longest.len() && word.as_str() < longest.as_str()) {
            longest = word.clone();
        }
    }
    Summary { words: words.len() as i64, distinct: ranked.len(), letters: letters, longest: longest }
}

fn length_histogram(words: &Vec<String>) -> Vec<i64> {
    let mut buckets: Vec<i64> = Vec::new();
    for i in 0..words.len() {
        let n = words[i].len();
        while buckets.len() <= n {
            buckets.push(0);
        }
        buckets[n] += 1;
    }
    buckets
}

fn bar(count: i64, scale: i64) -> String {
    let mut out = String::new();
    let mut left = count / scale;
    while left > 0 {
        out.push('#');
        left -= 1;
    }
    out
}

fn main() {
    let seed: u64 = 2024 + 0; // bench:body
    let mut rng = Lcg::new(seed);
    let text = make_text(&mut rng, WORDS);
    let words = tokenize(text.as_str());
    let counts = count_words(&words);
    let ranked = rank(&counts);
    let summary = summarize(&words, &ranked);
    println!(
        "{} words, {} distinct, {} letters, longest `{}`",
        summary.words,
        summary.distinct,
        summary.letters,
        summary.longest
    );
    let milli = summary.letters * 1000 / summary.words;
    println!("average length {}.{:03}", milli / 1000, milli % 1000);
    let top = if ranked.len() < TOP { ranked.len() } else { TOP };
    for i in 0..top {
        println!("{:>2}. {:<12} {:>5}", i + 1, ranked[i].word, ranked[i].count);
    }
    let buckets = length_histogram(&words);
    for n in 1..buckets.len() {
        if buckets[n] > 0 {
            println!("{:>2} {:>5} {}", n, buckets[n], bar(buckets[n], 40));
        }
    }
    let mut checksum: u64 = 17;
    for i in 0..ranked.len() {
        checksum = checksum
            .wrapping_mul(31)
            .wrapping_add((ranked[i].count as u64).wrapping_mul(ranked[i].word.len() as u64));
    }
    println!("checksum {}", checksum);
}
