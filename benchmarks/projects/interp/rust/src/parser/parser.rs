use crate::ast::{Ast, BinaryOp, Expr, Stmt, UnaryOp};
use std::mem::replace;
use crate::diag::Error;
use crate::token::{Kind, Token, binding_power, name_of};

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    ast: Ast,
}

fn binary_op(kind: Kind) -> Option<BinaryOp> {
    match kind {
        Kind::Plus => Some(BinaryOp::Add),
        Kind::Minus => Some(BinaryOp::Sub),
        Kind::Star => Some(BinaryOp::Mul),
        Kind::Slash => Some(BinaryOp::Div),
        Kind::Percent => Some(BinaryOp::Rem),
        Kind::Equal => Some(BinaryOp::Equal),
        Kind::NotEqual => Some(BinaryOp::NotEqual),
        Kind::Less => Some(BinaryOp::Less),
        Kind::LessEqual => Some(BinaryOp::LessEqual),
        Kind::Greater => Some(BinaryOp::Greater),
        Kind::GreaterEqual => Some(BinaryOp::GreaterEqual),
        Kind::And => Some(BinaryOp::And),
        Kind::Or => Some(BinaryOp::Or),
        _ => None,
    }
}

impl Parser {
    fn kind(&self) -> Kind {
        self.tokens[self.pos].kind
    }

    fn kind_after(&self) -> Kind {
        if self.pos + 1 < self.tokens.len() { self.tokens[self.pos + 1].kind } else { Kind::End }
    }

    fn line(&self) -> i32 {
        self.tokens[self.pos].line
    }

    fn fail(&self, message: String) -> Error {
        Error::new("parse", self.line(), message)
    }

    /// Step over the current token and say where it was.
    fn advance(&mut self) -> usize {
        let index = self.pos;
        if self.kind() != Kind::End {
            self.pos += 1;
        }
        index
    }

    fn accept(&mut self, kind: Kind) -> bool {
        if self.kind() == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: Kind) -> Result<usize, Error> {
        if self.kind() == kind {
            Ok(self.advance())
        } else {
            Err(self.fail(format!("expected {}, found {}", name_of(kind), name_of(self.kind()))))
        }
    }

    fn name(&mut self) -> Result<String, Error> {
        let index = self.expect(Kind::Name)?;
        Ok(self.tokens[index].text.clone())
    }

    fn program(&mut self) -> Result<(), Error> {
        while self.kind() != Kind::End {
            let statement = self.statement()?;
            self.ast.top.push(statement);
        }
        Ok(())
    }

    fn statement(&mut self) -> Result<usize, Error> {
        match self.kind() {
            Kind::Let => self.let_statement(),
            Kind::Fn => self.function(),
            Kind::If => self.if_statement(),
            Kind::While => self.while_statement(),
            Kind::Return => self.return_statement(),
            Kind::LeftBrace => self.block(),
            _ => self.simple_statement(),
        }
    }

    fn let_statement(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.advance();
        let name = self.name()?;
        self.expect(Kind::Assign)?;
        let value = self.expression(1)?;
        self.expect(Kind::Semicolon)?;
        Ok(self.ast.add_stmt(Stmt::Let(name, value), line))
    }

    fn function(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.advance();
        let name = self.name()?;
        self.expect(Kind::LeftParen)?;
        let mut params: Vec<String> = Vec::new();
        while self.kind() != Kind::RightParen {
            let param = self.name()?;
            params.push(param);
            if !self.accept(Kind::Comma) {
                break;
            }
        }
        self.expect(Kind::RightParen)?;
        let body = self.block()?;
        Ok(self.ast.add_stmt(Stmt::Function(name, params, body), line))
    }

    fn if_statement(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.advance();
        let condition = self.expression(1)?;
        let then = self.block()?;
        let mut otherwise: Option<usize> = None;
        if self.accept(Kind::Else) {
            if self.kind() == Kind::If {
                otherwise = Some(self.if_statement()?);
            } else {
                otherwise = Some(self.block()?);
            }
        }
        Ok(self.ast.add_stmt(Stmt::If(condition, then, otherwise), line))
    }

    fn while_statement(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.advance();
        let condition = self.expression(1)?;
        let body = self.block()?;
        Ok(self.ast.add_stmt(Stmt::While(condition, body), line))
    }

    fn return_statement(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.advance();
        let mut value: Option<usize> = None;
        if self.kind() != Kind::Semicolon {
            value = Some(self.expression(1)?);
        }
        self.expect(Kind::Semicolon)?;
        Ok(self.ast.add_stmt(Stmt::Return(value), line))
    }

    fn block(&mut self) -> Result<usize, Error> {
        let line = self.line();
        self.expect(Kind::LeftBrace)?;
        let mut items: Vec<usize> = Vec::new();
        while self.kind() != Kind::RightBrace && self.kind() != Kind::End {
            let item = self.statement()?;
            items.push(item);
        }
        self.expect(Kind::RightBrace)?;
        Ok(self.ast.add_stmt(Stmt::Block(items), line))
    }

    /// An assignment or an expression used as a statement.
    fn simple_statement(&mut self) -> Result<usize, Error> {
        let line = self.line();
        if self.kind() == Kind::Name && self.kind_after() == Kind::Assign {
            let name = self.name()?;
            self.advance();
            let value = self.expression(1)?;
            self.expect(Kind::Semicolon)?;
            return Ok(self.ast.add_stmt(Stmt::Assign(name, value), line));
        }
        let value = self.expression(1)?;
        self.expect(Kind::Semicolon)?;
        Ok(self.ast.add_stmt(Stmt::Expr(value), line))
    }

    /// A chain of binary operators that all hold at least as tightly as `min_power`.
    fn expression(&mut self, min_power: i32) -> Result<usize, Error> {
        let mut left = self.unary()?;
        loop {
            let kind = self.kind();
            let power = binding_power(kind);
            if power == 0 || power < min_power {
                break;
            }
            let line = self.line();
            self.advance();
            let right = self.expression(power + 1)?;
            let op = match binary_op(kind) {
                Some(op) => op,
                None => return Err(self.fail(format!("{} is not an operator", name_of(kind)))),
            };
            left = self.ast.add_expr(Expr::Binary(op, left, right), line);
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<usize, Error> {
        let line = self.line();
        if self.accept(Kind::Minus) {
            let operand = self.unary()?;
            return Ok(self.ast.add_expr(Expr::Unary(UnaryOp::Negate, operand), line));
        }
        if self.accept(Kind::Not) {
            let operand = self.unary()?;
            return Ok(self.ast.add_expr(Expr::Unary(UnaryOp::Not, operand), line));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<usize, Error> {
        let mut value = self.primary()?;
        while self.kind() == Kind::LeftBracket {
            let line = self.line();
            self.advance();
            let index = self.expression(1)?;
            self.expect(Kind::RightBracket)?;
            value = self.ast.add_expr(Expr::Index(value, index), line);
        }
        Ok(value)
    }

    /// Expressions separated by commas, up to and including `close`.
    fn arguments(&mut self, close: Kind) -> Result<Vec<usize>, Error> {
        let mut items: Vec<usize> = Vec::new();
        while self.kind() != close {
            let item = self.expression(1)?;
            items.push(item);
            if !self.accept(Kind::Comma) {
                break;
            }
        }
        self.expect(close)?;
        Ok(items)
    }

    fn primary(&mut self) -> Result<usize, Error> {
        let line = self.line();
        let kind = self.kind();
        let index = self.advance();
        match kind {
            Kind::Int => {
                let number = self.tokens[index].text.parse::<i64>().ok();
                match number {
                    Some(n) => Ok(self.ast.add_expr(Expr::Int(n), line)),
                    None => Err(Error::new("parse", line, String::from("the number is too large"))),
                }
            }
            Kind::Str => {
                let text = self.tokens[index].text.clone();
                Ok(self.ast.add_expr(Expr::Str(text), line))
            }
            Kind::True => Ok(self.ast.add_expr(Expr::Bool(true), line)),
            Kind::False => Ok(self.ast.add_expr(Expr::Bool(false), line)),
            Kind::Nil => Ok(self.ast.add_expr(Expr::Nil, line)),
            Kind::Name => {
                let name = self.tokens[index].text.clone();
                if self.accept(Kind::LeftParen) {
                    let args = self.arguments(Kind::RightParen)?;
                    Ok(self.ast.add_expr(Expr::Call(name, args), line))
                } else {
                    Ok(self.ast.add_expr(Expr::Name(name), line))
                }
            }
            Kind::LeftParen => {
                let inner = self.expression(1)?;
                self.expect(Kind::RightParen)?;
                Ok(inner)
            }
            Kind::LeftBracket => {
                let items = self.arguments(Kind::RightBracket)?;
                Ok(self.ast.add_expr(Expr::List(items), line))
            }
            _ => Err(Error::new("parse", line, format!("unexpected {}", name_of(kind)))),
        }
    }
}

/// Turn tokens into a program.
pub fn parse(tokens: Vec<Token>) -> Result<Ast, Error> {
    let mut parser = Parser { tokens: tokens, pos: 0, ast: Ast::new() };
    parser.program()?;
    Ok(replace(&mut parser.ast, Ast::new()))
}
