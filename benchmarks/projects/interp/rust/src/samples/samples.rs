/// A program to run, one source line per element.
pub struct Sample {
    pub name: &'static str,
    pub lines: Vec<&'static str>,
}

fn sample(name: &'static str, lines: &[&'static str]) -> Sample {
    let mut copy: Vec<&'static str> = Vec::new();
    for line in lines {
        copy.push(*line);
    }
    Sample { name: name, lines: copy }
}

fn numbers() -> Sample {
    let lines = [
        "# recursion, loops and arithmetic",
        "fn fib(n) {",
        "  if n < 2 { return n; }",
        "  return fib(n - 1) + fib(n - 2);",
        "}",
        "fn fact(n) {",
        "  let result = 1;",
        "  while n > 1 { result = result * n; n = n - 1; }",
        "  return result;",
        "}",
        "let i = 0;",
        "let line = [];",
        "while i < 12 { line = push(line, fib(i)); i = i + 1; }",
        "print(\"fib\", line);",
        "print(\"fact\", fact(10), fact(15));",
        "print(\"mixed\", (3 + 4) * 5 - 18 / 4 % 3, -7 + 2, not (1 < 2));",
    ];
    sample("numbers", lines.as_slice())
}

fn primes() -> Sample {
    let lines = [
        "fn primes(limit) {",
        "  let sieve = [];",
        "  let i = 0;",
        "  while i <= limit { sieve = push(sieve, true); i = i + 1; }",
        "  let found = [];",
        "  let n = 2;",
        "  while n <= limit {",
        "    if sieve[n] {",
        "      found = push(found, n);",
        "      let m = n * n;",
        "      while m <= limit { sieve = set(sieve, m, false); m = m + n; }",
        "    }",
        "    n = n + 1;",
        "  }",
        "  return found;",
        "}",
        "let ps = primes(60);",
        "print(len(ps), \"primes:\", ps);",
    ];
    sample("primes", lines.as_slice())
}

fn words() -> Sample {
    let lines = [
        "fn repeat(text, times) {",
        "  let out = \"\";",
        "  while times > 0 { out = out + text; times = times - 1; }",
        "  return out;",
        "}",
        "fn shout(words) {",
        "  let out = [];",
        "  let i = 0;",
        "  while i < len(words) { out = push(out, upper(words[i]) + \"!\"); i = i + 1; }",
        "  return out;",
        "}",
        "let words = [\"quick\", \"brown\", \"fox\"];",
        "print(join(shout(words), \" \"));",
        "print(repeat(\"ab\", 3) + \"-\" + str(len(words)), \"tab\\there\");",
        "print(\"fox\" < \"quick\", \"a\" == \"a\", words == [\"quick\", \"brown\", \"fox\"], words[1][0]);",
    ];
    sample("words", lines.as_slice())
}

fn sorting() -> Sample {
    let lines = [
        "fn sort(items) {",
        "  let i = 1;",
        "  while i < len(items) {",
        "    let j = i;",
        "    while j > 0 and items[j - 1] > items[j] {",
        "      let held = items[j];",
        "      items = set(items, j, items[j - 1]);",
        "      items = set(items, j - 1, held);",
        "      j = j - 1;",
        "    }",
        "    i = i + 1;",
        "  }",
        "  return items;",
        "}",
        "let data = [];",
        "let seed = 7;",
        "let k = 0;",
        "while k < 16 { seed = (seed * 37 + 11) % 101; data = push(data, seed); k = k + 1; }",
        "print(\"before\", data);",
        "print(\"after \", sort(data));",
        "print(\"extremes\", min(data[0], data[1]), max(data[0], data[1]), abs(0 - 5), range(4));",
        "if len(data) > 20 { print(\"long\"); } else if len(data) > 10 { print(\"medium\"); } else { print(\"short\"); }",
    ];
    sample("sorting", lines.as_slice())
}

fn division() -> Sample {
    let lines = [
        "let a = 10;",
        "let b = a - 10;",
        "print(\"before the division\");",
        "print(a / b);",
        "print(\"never printed\");",
    ];
    sample("division by zero", lines.as_slice())
}

fn recursion() -> Sample {
    let lines = ["fn down(n) { return down(n + 1); }", "print(down(0));"];
    sample("endless recursion", lines.as_slice())
}

fn broken_syntax() -> Sample {
    let lines = ["let x = 1;", "let y = (x + ;", "print(y);"];
    sample("broken syntax", lines.as_slice())
}

fn broken_text() -> Sample {
    let lines = ["let s = \"no end", "print(s);"];
    sample("broken text", lines.as_slice())
}

/// Every sample, the ones that fail last.
pub fn all() -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    out.push(numbers());
    out.push(primes());
    out.push(words());
    out.push(sorting());
    out.push(division());
    out.push(recursion());
    out.push(broken_syntax());
    out.push(broken_text());
    out
}
