#[derive(Clone, Copy, PartialEq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

#[derive(Clone, Copy, PartialEq)]
pub enum UnaryOp {
    Negate,
    Not,
}

/// An expression. Operands are positions in `Ast::exprs`.
pub enum Expr {
    Int(i64),
    Str(String),
    Bool(bool),
    Nil,
    Name(String),
    List(Vec<usize>),
    Unary(UnaryOp, usize),
    Binary(BinaryOp, usize, usize),
    Call(String, Vec<usize>),
    Index(usize, usize),
}

/// A statement. Expressions are positions in `Ast::exprs`, statements in `Ast::stmts`.
pub enum Stmt {
    Let(String, usize),
    Assign(String, usize),
    Expr(usize),
    If(usize, usize, Option<usize>),
    While(usize, usize),
    Block(Vec<usize>),
    Return(Option<usize>),
    Function(String, Vec<String>, usize),
}

/// Something from the program together with the line it started on.
pub struct Node<T> {
    pub item: T,
    pub line: i32,
}

/// A whole program. Nodes refer to each other by position, so the tree needs no pointers.
pub struct Ast {
    pub exprs: Vec<Node<Expr>>,
    pub stmts: Vec<Node<Stmt>>,
    /// The statements of the program itself, in order.
    pub top: Vec<usize>,
}

impl Ast {
    pub fn new() -> Ast {
        Ast { exprs: Vec::new(), stmts: Vec::new(), top: Vec::new() }
    }

    pub fn add_expr(&mut self, expr: Expr, line: i32) -> usize {
        self.exprs.push(Node { item: expr, line: line });
        self.exprs.len() - 1
    }

    pub fn add_stmt(&mut self, stmt: Stmt, line: i32) -> usize {
        self.stmts.push(Node { item: stmt, line: line });
        self.stmts.len() - 1
    }

    pub fn expr(&self, id: usize) -> &Expr {
        &self.exprs[id].item
    }

    pub fn stmt(&self, id: usize) -> &Stmt {
        &self.stmts[id].item
    }

    pub fn expr_line(&self, id: usize) -> i32 {
        self.exprs[id].line
    }

    pub fn stmt_line(&self, id: usize) -> i32 {
        self.stmts[id].line
    }
}

/// An operator as it is written in a program.
pub fn op_text(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Equal => "==",
        BinaryOp::NotEqual => "!=",
        BinaryOp::Less => "<",
        BinaryOp::LessEqual => "<=",
        BinaryOp::Greater => ">",
        BinaryOp::GreaterEqual => ">=",
        BinaryOp::And => "and",
        BinaryOp::Or => "or",
    }
}
