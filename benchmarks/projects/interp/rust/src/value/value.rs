/// What an expression of a program evaluates to.
#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<Value>),
}

impl Value {
    /// Whether the value counts as true in a condition.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Nil => false,
            Value::Bool(b) => *b,
            Value::Int(n) => *n != 0,
            Value::Str(s) => !s.is_empty(),
            Value::List(items) => !items.is_empty(),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "a truth value",
            Value::Int(_) => "a number",
            Value::Str(_) => "text",
            Value::List(_) => "a list",
        }
    }

    /// The value as `print` shows it.
    pub fn to_text(&self) -> String {
        match self {
            Value::Nil => String::from("nil"),
            Value::Bool(b) => {
                if *b { String::from("true") } else { String::from("false") }
            }
            Value::Int(n) => format!("{}", *n),
            Value::Str(s) => s.clone(),
            Value::List(items) => {
                let mut out = String::from("[");
                for i in 0..items.len() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(items[i].quoted().as_str());
                }
                out.push_str("]");
                out
            }
        }
    }

    /// The value as it is shown inside a list: text keeps its quotes.
    pub fn quoted(&self) -> String {
        match self {
            Value::Str(s) => format!("\"{}\"", s.as_str()),
            _ => self.to_text(),
        }
    }

    pub fn equals(&self, other: &Value) -> bool {
        match self {
            Value::Nil => {
                match other {
                    Value::Nil => true,
                    _ => false,
                }
            }
            Value::Bool(a) => {
                match other {
                    Value::Bool(b) => *a == *b,
                    _ => false,
                }
            }
            Value::Int(a) => {
                match other {
                    Value::Int(b) => *a == *b,
                    _ => false,
                }
            }
            Value::Str(a) => {
                match other {
                    Value::Str(b) => a.as_str() == b.as_str(),
                    _ => false,
                }
            }
            Value::List(a) => {
                match other {
                    Value::List(b) => lists_equal(a, b),
                    _ => false,
                }
            }
        }
    }
}

fn lists_equal(a: &Vec<Value>, b: &Vec<Value>) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        if !a[i].equals(&b[i]) {
            return false;
        }
    }
    true
}

/// Order two values: negative, zero or positive, or `None` when they cannot be ordered.
pub fn compare(a: &Value, b: &Value) -> Option<i32> {
    if let Value::Int(x) = a {
        if let Value::Int(y) = b {
            if *x < *y {
                return Some(-1);
            }
            if *x > *y {
                return Some(1);
            }
            return Some(0);
        }
    }
    if let Value::Str(x) = a {
        if let Value::Str(y) = b {
            if x.as_str() < y.as_str() {
                return Some(-1);
            }
            if x.as_str() > y.as_str() {
                return Some(1);
            }
            return Some(0);
        }
    }
    None
}
