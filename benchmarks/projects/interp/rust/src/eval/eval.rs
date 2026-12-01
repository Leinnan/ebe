use std::collections::HashMap;
use crate::ast::{Ast, BinaryOp, Expr, Stmt, UnaryOp, op_text};
use crate::builtins;
use crate::diag::Error;
use crate::scope::Scope;
use crate::value::{Value, compare};

const MAX_DEPTH: i32 = 200;

#[derive(Clone)]
struct Function {
    params: Vec<String>,
    body: usize,
}

/// What executing a statement asks of the statements around it.
enum Flow {
    Next,
    Return(Value),
}

/// Runs a program: its functions, its variables and what it printed.
pub struct Machine {
    functions: HashMap<String, Function>,
    /// One scope per function call in progress; the first holds the program's own variables.
    stack: Vec<Scope>,
    pub output: Vec<String>,
    pub steps: i64,
    depth: i32,
}

/// What one executed statement adds to the step count.
fn step_cost() -> i64 {
    1 + 0 // bench:body
}

fn fail(line: i32, message: String) -> Error {
    Error::new("run", line, message)
}

fn int_binary(op: BinaryOp, a: i64, b: i64, line: i32) -> Result<Value, Error> {
    match op {
        BinaryOp::Add => Ok(Value::Int(a.wrapping_add(b))),
        BinaryOp::Sub => Ok(Value::Int(a.wrapping_sub(b))),
        BinaryOp::Mul => Ok(Value::Int(a.wrapping_mul(b))),
        BinaryOp::Div => {
            if b == 0 {
                Err(fail(line, String::from("division by zero")))
            } else {
                Ok(Value::Int(a.wrapping_div(b)))
            }
        }
        BinaryOp::Rem => {
            if b == 0 {
                Err(fail(line, String::from("division by zero")))
            } else {
                Ok(Value::Int(a.wrapping_rem(b)))
            }
        }
        _ => Err(fail(line, format!("`{}` does not work on numbers", op_text(op)))),
    }
}

fn ordered(op: BinaryOp, order: i32) -> Option<bool> {
    match op {
        BinaryOp::Less => Some(order < 0),
        BinaryOp::LessEqual => Some(order <= 0),
        BinaryOp::Greater => Some(order > 0),
        BinaryOp::GreaterEqual => Some(order >= 0),
        _ => None,
    }
}

fn binary(op: BinaryOp, left: &Value, right: &Value, line: i32) -> Result<Value, Error> {
    if op == BinaryOp::Equal {
        return Ok(Value::Bool(left.equals(right)));
    }
    if op == BinaryOp::NotEqual {
        return Ok(Value::Bool(!left.equals(right)));
    }
    if let Some(order) = compare(left, right) {
        if let Some(answer) = ordered(op, order) {
            return Ok(Value::Bool(answer));
        }
    }
    if let Value::Int(a) = left {
        if let Value::Int(b) = right {
            return int_binary(op, *a, *b, line);
        }
    }
    if op == BinaryOp::Add {
        if let Value::Str(a) = left {
            if let Value::Str(b) = right {
                return Ok(Value::Str(format!("{}{}", a.as_str(), b.as_str())));
            }
        }
        if let Value::List(a) = left {
            if let Value::List(b) = right {
                let mut items = a.clone();
                for i in 0..b.len() {
                    items.push(b[i].clone());
                }
                return Ok(Value::List(items));
            }
        }
    }
    Err(fail(
            line,
            format!("cannot apply `{}` to {} and {}", op_text(op), left.type_name(), right.type_name())
        ))
}

fn unary(op: UnaryOp, value: &Value, line: i32) -> Result<Value, Error> {
    match op {
        UnaryOp::Not => Ok(Value::Bool(!value.truthy())),
        UnaryOp::Negate => {
            match value {
                Value::Int(n) => Ok(Value::Int(0_i64.wrapping_sub(*n))),
                other => Err(fail(line, format!("cannot negate {}", other.type_name()))),
            }
        }
    }
}

fn index_value(target: &Value, index: &Value, line: i32) -> Result<Value, Error> {
    let at = match index {
        Value::Int(n) => *n,
        other => return Err(fail(line, format!("a position must be a number, not {}", other.type_name()))),
    };
    match target {
        Value::List(items) => {
            if at < 0 || (at as usize) >= items.len() {
                return Err(fail(line, format!("position {} is outside a list of {}", at, items.len())));
            }
            Ok(items[at as usize].clone())
        }
        Value::Str(text) => {
            if at < 0 || (at as usize) >= text.len() {
                return Err(fail(line, format!("position {} is outside text of {}", at, text.len())));
            }
            let start = at as usize;
            Ok(Value::Str(text.as_str()[start..start + 1].to_string()))
        }
        other => Err(fail(line, format!("cannot take a position of {}", other.type_name()))),
    }
}

impl Machine {
    pub fn new() -> Machine {
        let mut stack: Vec<Scope> = Vec::new();
        stack.push(Scope::new());
        Machine { functions: HashMap::new(), stack: stack, output: Vec::new(), steps: 0, depth: 0 }
    }

    /// Execute a whole program.
    pub fn run(&mut self, ast: &Ast) -> Result<(), Error> {
        for i in 0..ast.top.len() {
            let id = ast.top[i];
            if let Flow::Return(_) = self.exec(ast, id)? {
                return Err(fail(ast.stmt_line(id), String::from("`return` outside a function")));
            }
        }
        Ok(())
    }

    fn top(&mut self) -> &mut Scope {
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    fn lookup(&self, name: &String) -> Option<Value> {
        let last = self.stack.len() - 1;
        match self.stack[last].lookup(name) {
            Some(value) => Some(value),
            None => {
                if last > 0 { self.stack[0].lookup(name) } else { None }
            }
        }
    }

    fn assign(&mut self, name: &String, value: Value) -> bool {
        let last = self.stack.len() - 1;
        if self.stack[last].has(name) {
            return self.stack[last].assign(name, value);
        }
        self.stack[0].assign(name, value)
    }

    fn block(&mut self, ast: &Ast, items: &Vec<usize>) -> Result<Flow, Error> {
        for i in 0..items.len() {
            if let Flow::Return(value) = self.exec(ast, items[i])? {
                return Ok(Flow::Return(value));
            }
        }
        Ok(Flow::Next)
    }

    fn exec(&mut self, ast: &Ast, id: usize) -> Result<Flow, Error> {
        self.steps += step_cost();
        let line = ast.stmt_line(id);
        match ast.stmt(id) {
            Stmt::Let(name, value) => {
                let value = self.eval(ast, *value)?;
                self.top().define(name, value);
                Ok(Flow::Next)
            }
            Stmt::Assign(name, value) => {
                let value = self.eval(ast, *value)?;
                if !self.assign(name, value) {
                    return Err(fail(line, format!("cannot assign to the unknown name `{}`", name.as_str())));
                }
                Ok(Flow::Next)
            }
            Stmt::Expr(value) => {
                self.eval(ast, *value)?;
                Ok(Flow::Next)
            }
            Stmt::If(condition, then, otherwise) => {
                if self.eval(ast, *condition)?.truthy() {
                    self.exec(ast, *then)
                } else {
                    match otherwise {
                        Some(other) => self.exec(ast, *other),
                        None => Ok(Flow::Next),
                    }
                }
            }
            Stmt::While(condition, body) => {
                while self.eval(ast, *condition)?.truthy() {
                    if let Flow::Return(value) = self.exec(ast, *body)? {
                        return Ok(Flow::Return(value));
                    }
                }
                Ok(Flow::Next)
            }
            Stmt::Block(items) => {
                self.top().enter();
                let flow = self.block(ast, items);
                self.top().leave();
                flow
            }
            Stmt::Return(value) => {
                match value {
                    Some(value) => Ok(Flow::Return(self.eval(ast, *value)?)),
                    None => Ok(Flow::Return(Value::Nil)),
                }
            }
            Stmt::Function(name, params, body) => {
                self.functions.insert(name.clone(), Function { params: params.clone(), body: *body });
                Ok(Flow::Next)
            }
        }
    }

    fn eval(&mut self, ast: &Ast, id: usize) -> Result<Value, Error> {
        let line = ast.expr_line(id);
        match ast.expr(id) {
            Expr::Int(n) => Ok(Value::Int(*n)),
            Expr::Str(text) => Ok(Value::Str(text.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Nil => Ok(Value::Nil),
            Expr::Name(name) => {
                match self.lookup(name) {
                    Some(value) => Ok(value),
                    None => Err(fail(line, format!("unknown name `{}`", name.as_str()))),
                }
            }
            Expr::List(items) => {
                let mut values: Vec<Value> = Vec::new();
                for i in 0..items.len() {
                    let value = self.eval(ast, items[i])?;
                    values.push(value);
                }
                Ok(Value::List(values))
            }
            Expr::Unary(op, operand) => {
                let value = self.eval(ast, *operand)?;
                unary(*op, &value, line)
            }
            Expr::Binary(op, left, right) => {
                let first = self.eval(ast, *left)?;
                if *op == BinaryOp::And {
                    if !first.truthy() {
                        return Ok(first);
                    }
                    return self.eval(ast, *right);
                }
                if *op == BinaryOp::Or {
                    if first.truthy() {
                        return Ok(first);
                    }
                    return self.eval(ast, *right);
                }
                let second = self.eval(ast, *right)?;
                binary(*op, &first, &second, line)
            }
            Expr::Call(name, args) => {
                let mut values: Vec<Value> = Vec::new();
                for i in 0..args.len() {
                    let value = self.eval(ast, args[i])?;
                    values.push(value);
                }
                self.call(ast, name, &values, line)
            }
            Expr::Index(target, index) => {
                let from = self.eval(ast, *target)?;
                let at = self.eval(ast, *index)?;
                index_value(&from, &at, line)
            }
        }
    }

    fn call(&mut self, ast: &Ast, name: &String, args: &Vec<Value>, line: i32) -> Result<Value, Error> {
        if let Some(value) = builtins::call(name.as_str(), args, line, &mut self.output)? {
            return Ok(value);
        }
        let function = match self.functions.get(name) {
            Some(function) => function.clone(),
            None => return Err(fail(line, format!("unknown function `{}`", name.as_str()))),
        };
        if function.params.len() != args.len() {
            return Err(fail(
                    line,
                    format!("`{}` takes {} arguments, not {}", name.as_str(), function.params.len(), args.len())
                ));
        }
        if self.depth >= MAX_DEPTH {
            return Err(fail(line, format!("`{}` calls itself too deeply", name.as_str())));
        }
        let mut scope = Scope::new();
        for i in 0..args.len() {
            scope.define(&function.params[i], args[i].clone());
        }
        self.stack.push(scope);
        self.depth += 1;
        let flow = self.exec(ast, function.body);
        self.depth -= 1;
        self.stack.pop();
        match flow? {
            Flow::Return(value) => Ok(value),
            Flow::Next => Ok(Value::Nil),
        }
    }
}
