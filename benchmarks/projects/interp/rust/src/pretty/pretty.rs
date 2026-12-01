use crate::ast::{Ast, Expr, Stmt, UnaryOp, op_text};

/// How large a program is.
pub struct Stats {
    pub exprs: usize,
    pub stmts: usize,
    pub calls: usize,
    /// How deeply statements are nested at most.
    pub deepest: usize,
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b == 10 {
            out.push_str("\\n");
        } else if b == 9 {
            out.push_str("\\t");
        } else if b == 34 {
            out.push_str("\\\"");
        } else if b == 92 {
            out.push_str("\\\\");
        } else {
            out.push(b as char);
        }
    }
    out
}

fn list_text(ast: &Ast, items: &Vec<usize>) -> String {
    let mut out = String::new();
    for i in 0..items.len() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(expr_text(ast, items[i]).as_str());
    }
    out
}

/// An expression as source text, with every binary operation in brackets.
pub fn expr_text(ast: &Ast, id: usize) -> String {
    match ast.expr(id) {
        Expr::Int(n) => format!("{}", *n),
        Expr::Str(text) => format!("\"{}\"", escape(text.as_str())),
        Expr::Bool(b) => {
            if *b { String::from("true") } else { String::from("false") }
        }
        Expr::Nil => String::from("nil"),
        Expr::Name(name) => name.clone(),
        Expr::List(items) => format!("[{}]", list_text(ast, items)),
        Expr::Unary(op, operand) => {
            match op {
                UnaryOp::Negate => format!("-{}", expr_text(ast, *operand)),
                UnaryOp::Not => format!("not {}", expr_text(ast, *operand)),
            }
        }
        Expr::Binary(op, left, right) => {
            format!("({} {} {})", expr_text(ast, *left), op_text(*op), expr_text(ast, *right))
        }
        Expr::Call(name, args) => format!("{}({})", name.as_str(), list_text(ast, args)),
        Expr::Index(target, index) => format!("{}[{}]", expr_text(ast, *target), expr_text(ast, *index)),
    }
}

fn indent(out: &mut String, depth: usize) {
    for _i in 0..depth {
        out.push_str("  ");
    }
}

/// Write a block's statements between braces; the caller has written what comes before.
fn block_text(ast: &Ast, id: usize, depth: usize, out: &mut String) {
    out.push_str("{\n");
    match ast.stmt(id) {
        Stmt::Block(items) => {
            for i in 0..items.len() {
                stmt_text(ast, items[i], depth + 1, out);
            }
        }
        _ => stmt_text(ast, id, depth + 1, out),
    }
    indent(out, depth);
    out.push_str("}");
}

fn stmt_text(ast: &Ast, id: usize, depth: usize, out: &mut String) {
    indent(out, depth);
    match ast.stmt(id) {
        Stmt::Let(name, value) => {
            out.push_str(&format!("let {} = {};", name.as_str(), expr_text(ast, *value)));
        }
        Stmt::Assign(name, value) => {
            out.push_str(&format!("{} = {};", name.as_str(), expr_text(ast, *value)));
        }
        Stmt::Expr(value) => {
            out.push_str(&format!("{};", expr_text(ast, *value)));
        }
        Stmt::If(condition, then, otherwise) => {
            out.push_str(&format!("if {} ", expr_text(ast, *condition)));
            block_text(ast, *then, depth, out);
            if let Some(other) = otherwise {
                out.push_str(" else ");
                block_text(ast, *other, depth, out);
            }
        }
        Stmt::While(condition, body) => {
            out.push_str(&format!("while {} ", expr_text(ast, *condition)));
            block_text(ast, *body, depth, out);
        }
        Stmt::Block(_) => block_text(ast, id, depth, out),
        Stmt::Return(value) => {
            match value {
                Some(value) => out.push_str(&format!("return {};", expr_text(ast, *value))),
                None => out.push_str("return;"),
            }
        }
        Stmt::Function(name, params, body) => {
            out.push_str(&format!("fn {}(", name.as_str()));
            for i in 0..params.len() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(params[i].as_str());
            }
            out.push_str(") ");
            block_text(ast, *body, depth, out);
        }
    }
    out.push_str("\n");
}

/// The whole program as source text in one fixed layout.
pub fn render(ast: &Ast) -> String {
    let mut out = String::new();
    for i in 0..ast.top.len() {
        stmt_text(ast, ast.top[i], 0, &mut out);
    }
    out
}

fn depth_of(ast: &Ast, id: usize) -> usize {
    match ast.stmt(id) {
        Stmt::Block(items) => {
            let mut deepest = 0;
            for i in 0..items.len() {
                let depth = depth_of(ast, items[i]);
                if depth > deepest {
                    deepest = depth;
                }
            }
            deepest + 1
        }
        Stmt::If(_, then, otherwise) => {
            let first = depth_of(ast, *then);
            let second = match otherwise {
                Some(other) => depth_of(ast, *other),
                None => 0,
            };
            if first > second { first } else { second }
        }
        Stmt::While(_, body) => depth_of(ast, *body),
        Stmt::Function(_, _, body) => depth_of(ast, *body),
        _ => 0,
    }
}

pub fn measure(ast: &Ast) -> Stats {
    let mut calls = 0;
    for i in 0..ast.exprs.len() {
        if let Expr::Call(_, _) = ast.expr(i) {
            calls += 1;
        }
    }
    let mut deepest = 0;
    for i in 0..ast.top.len() {
        let depth = depth_of(ast, ast.top[i]);
        if depth > deepest {
            deepest = depth;
        }
    }
    Stats { exprs: ast.exprs.len(), stmts: ast.stmts.len(), calls: calls, deepest: deepest }
}
