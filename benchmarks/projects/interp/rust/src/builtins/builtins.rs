use crate::diag::Error;
use crate::value::Value;

fn fail(line: i32, message: String) -> Error {
    Error::new("run", line, message)
}

fn arity(name: &str, args: &Vec<Value>, count: usize, line: i32) -> Result<(), Error> {
    if args.len() == count {
        Ok(())
    } else {
        Err(fail(line, format!("`{}` takes {} arguments, not {}", name, count, args.len())))
    }
}

fn int_at(name: &str, args: &Vec<Value>, index: usize, line: i32) -> Result<i64, Error> {
    match &args[index] {
        Value::Int(n) => Ok(*n),
        other => Err(fail(line, format!("`{}` needs a number, not {}", name, other.type_name()))),
    }
}

fn list_at(name: &str, args: &Vec<Value>, index: usize, line: i32) -> Result<Vec<Value>, Error> {
    match &args[index] {
        Value::List(items) => Ok(items.clone()),
        other => Err(fail(line, format!("`{}` needs a list, not {}", name, other.type_name()))),
    }
}

fn text_at(name: &str, args: &Vec<Value>, index: usize, line: i32) -> Result<String, Error> {
    match &args[index] {
        Value::Str(text) => Ok(text.clone()),
        other => Err(fail(line, format!("`{}` needs text, not {}", name, other.type_name()))),
    }
}

pub fn join_texts(parts: &Vec<String>, separator: &str) -> String {
    let mut out = String::new();
    for i in 0..parts.len() {
        if i > 0 {
            out.push_str(separator);
        }
        out.push_str(parts[i].as_str());
    }
    out
}

fn texts_of(values: &Vec<Value>) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for i in 0..values.len() {
        parts.push(values[i].to_text());
    }
    parts
}

/// Run the built-in function `name`. `None` when there is no built-in of that name.
pub fn call(name: &str, args: &Vec<Value>, line: i32, output: &mut Vec<String>) -> Result<Option<Value>, Error> {
    if name == "print" {
        let parts = texts_of(args);
        output.push(join_texts(&parts, " "));
        return Ok(Some(Value::Nil));
    }
    if name == "len" {
        arity(name, args, 1, line)?;
        return match &args[0] {
            Value::Str(text) => Ok(Some(Value::Int(text.len() as i64))),
            Value::List(items) => Ok(Some(Value::Int(items.len() as i64))),
            other => Err(fail(line, format!("`len` needs text or a list, not {}", other.type_name()))),
        };
    }
    if name == "push" {
        arity(name, args, 2, line)?;
        let mut items = list_at(name, args, 0, line)?;
        items.push(args[1].clone());
        return Ok(Some(Value::List(items)));
    }
    if name == "set" {
        arity(name, args, 3, line)?;
        let mut items = list_at(name, args, 0, line)?;
        let index = int_at(name, args, 1, line)?;
        if index < 0 || (index as usize) >= items.len() {
            return Err(fail(line, format!("position {} is outside a list of {}", index, items.len())));
        }
        items[index as usize] = args[2].clone();
        return Ok(Some(Value::List(items)));
    }
    if name == "str" {
        arity(name, args, 1, line)?;
        return Ok(Some(Value::Str(args[0].to_text())));
    }
    if name == "range" {
        arity(name, args, 1, line)?;
        let count = int_at(name, args, 0, line)?;
        let mut items: Vec<Value> = Vec::new();
        let mut i: i64 = 0;
        while i < count {
            items.push(Value::Int(i));
            i += 1;
        }
        return Ok(Some(Value::List(items)));
    }
    if name == "join" {
        arity(name, args, 2, line)?;
        let items = list_at(name, args, 0, line)?;
        let separator = text_at(name, args, 1, line)?;
        let parts = texts_of(&items);
        return Ok(Some(Value::Str(join_texts(&parts, separator.as_str()))));
    }
    if name == "upper" {
        arity(name, args, 1, line)?;
        let text = text_at(name, args, 0, line)?;
        return Ok(Some(Value::Str(text.to_uppercase())));
    }
    if name == "abs" {
        arity(name, args, 1, line)?;
        let n = int_at(name, args, 0, line)?;
        return Ok(Some(Value::Int(if n < 0 { 0_i64.wrapping_sub(n) } else { n })));
    }
    if name == "min" || name == "max" {
        arity(name, args, 2, line)?;
        let a = int_at(name, args, 0, line)?;
        let b = int_at(name, args, 1, line)?;
        let smaller = if a < b { a } else { b };
        let larger = if a < b { b } else { a };
        return Ok(Some(Value::Int(if name == "min" { smaller } else { larger })));
    }
    Ok(None)
}
