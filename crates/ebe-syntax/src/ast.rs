//! Typed AST layer over the lossless syntax tree.
//!
//! Every AST type is a thin wrapper around a `SyntaxNode`; accessors return `Option` because the
//! tree may come from incomplete code.

use crate::kind::SyntaxKind::{self, *};
use crate::kind::{SyntaxNode, SyntaxToken};
use crate::unescape_string;

pub trait AstNode: Sized {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn cast(node: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;
}

fn child<N: AstNode>(parent: &SyntaxNode) -> Option<N> {
    parent.children().find_map(N::cast)
}

fn children<N: AstNode + 'static>(parent: &SyntaxNode) -> impl Iterator<Item = N> + use<N> {
    parent.children().filter_map(N::cast)
}

fn token(parent: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    parent.children_with_tokens().filter_map(|e| e.into_token()).find(|t| t.kind() == kind)
}

fn has_token(parent: &SyntaxNode, kind: SyntaxKind) -> bool {
    token(parent, kind).is_some()
}

macro_rules! ast_node {
    ($($name:ident = $kind:ident;)*) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(SyntaxNode);
        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool { kind == $kind }
            fn cast(node: SyntaxNode) -> Option<Self> {
                if node.kind() == $kind { Some($name(node)) } else { None }
            }
            fn syntax(&self) -> &SyntaxNode { &self.0 }
        }
    )*};
}

macro_rules! ast_enum {
    ($name:ident { $($variant:ident($ty:ident),)* }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name { $($variant($ty),)* }
        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool { $($ty::can_cast(kind))||* }
            fn cast(node: SyntaxNode) -> Option<Self> {
                $(if $ty::can_cast(node.kind()) { return $ty::cast(node).map($name::$variant); })*
                None
            }
            fn syntax(&self) -> &SyntaxNode {
                match self { $($name::$variant(it) => it.syntax(),)* }
            }
        }
    };
}

ast_node! {
    SourceFile = SOURCE_FILE;
    Fn = FN;
    ParamList = PARAM_LIST;
    Param = PARAM;
    SelfParam = SELF_PARAM;
    VariadicParam = VARIADIC_PARAM;
    RetType = RET_TYPE;
    GenericParams = GENERIC_PARAMS;
    GenericParam = GENERIC_PARAM;
    GenericArgs = GENERIC_ARGS;
    Struct = STRUCT;
    FieldList = FIELD_LIST;
    Field = FIELD;
    Enum = ENUM;
    VariantList = VARIANT_LIST;
    Variant = VARIANT;
    TupleFieldList = TUPLE_FIELD_LIST;
    TupleField = TUPLE_FIELD;
    Impl = IMPL;
    Const = CONST;
    Static = STATIC;
    Use = USE;
    UseTree = USE_TREE;
    UseTreeList = USE_TREE_LIST;
    ExternBlock = EXTERN_BLOCK;
    Attr = ATTR;
    Visibility = VISIBILITY;
    Name = NAME;
    NameRef = NAME_REF;
    Path = PATH;
    PathSegment = PATH_SEGMENT;
    Trait = TRAIT;
    AssocType = ASSOC_TYPE;
    TypeAlias = TYPE_ALIAS;
    SchemaNewtype = SCHEMA_NEWTYPE;
    SchemaWhere = SCHEMA_WHERE;
    SchemaConstraint = SCHEMA_CONSTRAINT;
    SchemaTagClause = SCHEMA_TAG_CLAUSE;
    ApiDecl = API_DECL;
    ApiInfo = API_INFO;
    ApiInfoField = API_INFO_FIELD;
    ApiSecurity = API_SECURITY;
    ApiRoute = API_ROUTE;
    ApiParamList = API_PARAM_LIST;
    ApiParam = API_PARAM;
    ApiResponseList = API_RESPONSE_LIST;
    ApiResponse = API_RESPONSE;
    OpenApiImport = OPENAPI_IMPORT;
    TraitRef = TRAIT_REF;
    TypeBoundList = TYPE_BOUND_LIST;
    TypeBound = TYPE_BOUND;
    WhereClause = WHERE_CLAUSE;
    WherePred = WHERE_PRED;
    AssocTypeArg = ASSOC_TYPE_ARG;

    PathType = PATH_TYPE;
    RefType = REF_TYPE;
    PtrType = PTR_TYPE;
    ArrayType = ARRAY_TYPE;
    SliceType = SLICE_TYPE;
    FnPtrType = FN_PTR_TYPE;
    UnitType = UNIT_TYPE;
    NeverType = NEVER_TYPE;
    InferType = INFER_TYPE;
    TupleType = TUPLE_TYPE;
    ClosureType = CLOSURE_TYPE;
    DynType = DYN_TYPE;
    ImplType = IMPL_TYPE;

    LetStmt = LET_STMT;
    ExprStmt = EXPR_STMT;
    DeferStmt = DEFER_STMT;

    Literal = LITERAL;
    PathExpr = PATH_EXPR;
    StructExpr = STRUCT_EXPR;
    StructExprFieldList = STRUCT_EXPR_FIELD_LIST;
    StructExprField = STRUCT_EXPR_FIELD;
    StructExprBase = STRUCT_EXPR_BASE;
    BlockExpr = BLOCK_EXPR;
    UncheckedExpr = UNCHECKED_EXPR;
    ConstBlockExpr = CONST_BLOCK_EXPR;
    IfExpr = IF_EXPR;
    LetCond = LET_COND;
    MatchExpr = MATCH_EXPR;
    MatchArmList = MATCH_ARM_LIST;
    MatchArm = MATCH_ARM;
    WhileExpr = WHILE_EXPR;
    LoopExpr = LOOP_EXPR;
    ForExpr = FOR_EXPR;
    ReturnExpr = RETURN_EXPR;
    BreakExpr = BREAK_EXPR;
    ContinueExpr = CONTINUE_EXPR;
    PrefixExpr = PREFIX_EXPR;
    BinExpr = BIN_EXPR;
    CallExpr = CALL_EXPR;
    ArgList = ARG_LIST;
    MethodCallExpr = METHOD_CALL_EXPR;
    FieldExpr = FIELD_EXPR;
    IndexExpr = INDEX_EXPR;
    CastExpr = CAST_EXPR;
    TryExpr = TRY_EXPR;
    RefExpr = REF_EXPR;
    ParenExpr = PAREN_EXPR;
    UnitExpr = UNIT_EXPR;
    ArrayExpr = ARRAY_EXPR;
    RangeExpr = RANGE_EXPR;
    TupleExpr = TUPLE_EXPR;
    ClosureExpr = CLOSURE_EXPR;
    ClosureParam = CLOSURE_PARAM;

    WildcardPat = WILDCARD_PAT;
    LiteralPat = LITERAL_PAT;
    IdentPat = IDENT_PAT;
    PathPat = PATH_PAT;
    TupleStructPat = TUPLE_STRUCT_PAT;
    RecordPat = RECORD_PAT;
    RecordPatField = RECORD_PAT_FIELD;
    RestPat = REST_PAT;
    OrPat = OR_PAT;
    RangePat = RANGE_PAT;
    TuplePat = TUPLE_PAT;
    MatchGuard = MATCH_GUARD;
}

ast_enum!(Item {
    Fn(Fn),
    Struct(Struct),
    Enum(Enum),
    Impl(Impl),
    Trait(Trait),
    Const(Const),
    Static(Static),
    Use(Use),
    ExternBlock(ExternBlock),
    TypeAlias(TypeAlias),
    SchemaNewtype(SchemaNewtype),
    ApiDecl(ApiDecl),
    OpenApiImport(OpenApiImport),
});

ast_enum!(Type {
    Path(PathType),
    Ref(RefType),
    Ptr(PtrType),
    Array(ArrayType),
    Slice(SliceType),
    FnPtr(FnPtrType),
    Unit(UnitType),
    Never(NeverType),
    Infer(InferType),
    Tuple(TupleType),
    Closure(ClosureType),
    Dyn(DynType),
    Impl(ImplType),
});

ast_enum!(Stmt {
    Let(LetStmt),
    Expr(ExprStmt),
    Defer(DeferStmt),
    Const(Const),
});

ast_enum!(Expr {
    Literal(Literal),
    Path(PathExpr),
    Struct(StructExpr),
    Block(BlockExpr),
    Unchecked(UncheckedExpr),
    ConstBlock(ConstBlockExpr),
    If(IfExpr),
    Match(MatchExpr),
    While(WhileExpr),
    Loop(LoopExpr),
    For(ForExpr),
    Return(ReturnExpr),
    Break(BreakExpr),
    Continue(ContinueExpr),
    Prefix(PrefixExpr),
    Bin(BinExpr),
    Call(CallExpr),
    MethodCall(MethodCallExpr),
    Field(FieldExpr),
    Index(IndexExpr),
    Cast(CastExpr),
    Try(TryExpr),
    Ref(RefExpr),
    Paren(ParenExpr),
    Unit(UnitExpr),
    Array(ArrayExpr),
    Range(RangeExpr),
    Tuple(TupleExpr),
    Closure(ClosureExpr),
});

ast_enum!(Pat {
    Wildcard(WildcardPat),
    Literal(LiteralPat),
    Ident(IdentPat),
    Path(PathPat),
    TupleStruct(TupleStructPat),
    Record(RecordPat),
    Or(OrPat),
    Range(RangePat),
    Tuple(TuplePat),
});

// --- shared helpers -------------------------------------------------------------------------

fn name_text(node: &SyntaxNode) -> Option<String> {
    child::<Name>(node).map(|n| n.text())
}

pub fn attrs(node: &SyntaxNode) -> impl Iterator<Item = Attr> {
    children::<Attr>(node)
}

pub fn has_attr(node: &SyntaxNode, name: &str) -> bool {
    attrs(node).any(|a| a.name().as_deref() == Some(name))
}

pub fn is_pub(node: &SyntaxNode) -> bool {
    child::<Visibility>(node).is_some()
}

/// The text of one line of a doc comment, without its three-character marker: the space
/// after the marker goes, deeper indentation stays, because it is how a code block inside a
/// comment is laid out.
fn doc_line(comment: &str) -> String {
    let text = &comment[3..];
    text.strip_prefix(' ').unwrap_or(text).trim_end().to_string()
}

/// Doc comment text (`///` lines) directly preceding the node's first token.
pub fn doc_comment(node: &SyntaxNode) -> Option<String> {
    let mut lines = Vec::new();
    let mut tok = node.first_token()?.prev_token();
    while let Some(t) = tok {
        match t.kind() {
            // `////` is an ordinary comment, as in `ebe test --doc`
            COMMENT if t.text().starts_with("///") && !t.text().starts_with("////") => {
                lines.push(doc_line(t.text()));
            }
            WHITESPACE if t.text().matches('\n').count() <= 1 => {}
            _ => break,
        }
        tok = t.prev_token();
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    Some(lines.join("\n"))
}

impl Name {
    pub fn text(&self) -> String {
        self.0.text().to_string()
    }
}

impl NameRef {
    pub fn text(&self) -> String {
        self.0.text().to_string()
    }
}

/// One argument of an attribute: `"text"` or `3` (no key), `flag` (no value) or
/// `key = "text"`. Numbers and booleans are kept as they are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrArg {
    pub key: String,
    pub value: String,
}

impl Attr {
    pub fn name(&self) -> Option<String> {
        child::<NameRef>(&self.0).map(|n| n.text())
    }

    /// The first string literal among the attribute's arguments: `#[link_name("sqrt")]`.
    pub fn first_string(&self) -> Option<String> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == STRING)
            .and_then(|t| crate::unescape_string(t.text()).ok())
    }

    /// The arguments between the parentheses: literals, names and `name = literal` pairs.
    /// `None` when they are anything else. `#[name]` has no arguments.
    pub fn args(&self) -> Option<Vec<AttrArg>> {
        let toks: Vec<SyntaxToken> = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .collect();
        // `#`, `[`, then the name (a node), then `( .. )` and `]`
        let rest = match toks.as_slice() {
            [hash, open, rest @ .., close]
                if hash.kind() == HASH && open.kind() == L_BRACK && close.kind() == R_BRACK =>
            {
                rest
            }
            _ => return None,
        };
        let inner = match rest {
            [] => return Some(Vec::new()),
            [open, inner @ .., close] if open.kind() == L_PAREN && close.kind() == R_PAREN => inner,
            _ => return None,
        };
        let literal = |toks: &[SyntaxToken]| -> Option<String> {
            match toks {
                [t] if t.kind() == STRING => crate::unescape_string(t.text()).ok(),
                [t] if matches!(t.kind(), INT | FLOAT | TRUE_KW | FALSE_KW) => {
                    Some(t.text().to_string())
                }
                [minus, t] if minus.kind() == MINUS && matches!(t.kind(), INT | FLOAT) => {
                    Some(format!("-{}", t.text()))
                }
                _ => None,
            }
        };
        let inner = match inner {
            [rest @ .., last] if last.kind() == COMMA && !rest.is_empty() => rest,
            _ => inner,
        };
        let mut args = Vec::new();
        if inner.is_empty() {
            return Some(args);
        }
        for part in inner.split(|t| t.kind() == COMMA) {
            let arg = match part {
                [key] if key.kind() == IDENT => {
                    AttrArg { key: key.text().to_string(), value: String::new() }
                }
                [key, eq, value @ ..] if key.kind() == IDENT && eq.kind() == EQ => {
                    AttrArg { key: key.text().to_string(), value: literal(value)? }
                }
                value => AttrArg { key: String::new(), value: literal(value)? },
            };
            args.push(arg);
        }
        Some(args)
    }

    /// For `#[link(name = "m")]`, `value_of("name")` returns `m`.
    pub fn value_of(&self, key: &str) -> Option<String> {
        let toks: Vec<SyntaxToken> = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .collect();
        for w in toks.windows(3) {
            if w[0].kind() == IDENT
                && w[0].text() == key
                && w[1].kind() == EQ
                && w[2].kind() == STRING
            {
                return crate::unescape_string(w[2].text()).ok();
            }
        }
        None
    }
}

// --- items ----------------------------------------------------------------------------------

impl SourceFile {
    pub fn items(&self) -> impl Iterator<Item = Item> {
        children(&self.0)
    }

    /// What the file says about its package: the `//!` lines it starts with.
    pub fn module_doc(&self) -> Option<String> {
        let mut lines = Vec::new();
        let mut tok = self.0.first_token();
        while let Some(t) = tok {
            match t.kind() {
                COMMENT if t.text().starts_with("//!") => lines.push(doc_line(t.text())),
                WHITESPACE => {}
                _ => break,
            }
            tok = t.next_token();
        }
        if lines.is_empty() {
            return None;
        }
        Some(lines.join("\n"))
    }
}

impl Fn {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
    pub fn body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
    pub fn is_unchecked(&self) -> bool {
        has_token(&self.0, UNCHECKED_KW)
    }
    pub fn is_const(&self) -> bool {
        has_token(&self.0, CONST_KW)
    }
    pub fn where_clause(&self) -> Option<WhereClause> {
        child(&self.0)
    }
}

impl RetType {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ParamList {
    pub fn self_param(&self) -> Option<SelfParam> {
        child(&self.0)
    }
    pub fn params(&self) -> impl Iterator<Item = Param> {
        children(&self.0)
    }
    /// The `...` that ends the parameters of a C function taking more arguments.
    pub fn variadic(&self) -> Option<VariadicParam> {
        child(&self.0)
    }
}

impl SelfParam {
    pub fn is_ref(&self) -> bool {
        has_token(&self.0, AMP)
    }
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
}

impl Param {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
}

impl GenericParams {
    pub fn params(&self) -> impl Iterator<Item = GenericParam> {
        children(&self.0)
    }
}

impl GenericParam {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    /// The traits after the colon of `T: A + B`.
    pub fn bounds(&self) -> impl Iterator<Item = TypeBound> {
        child::<TypeBoundList>(&self.0).into_iter().flat_map(|l| children::<TypeBound>(&l.0))
    }
}

impl GenericArgs {
    pub fn types(&self) -> impl Iterator<Item = Type> {
        children(&self.0)
    }
    /// The `Item = i32` arguments of a trait.
    pub fn assoc_args(&self) -> impl Iterator<Item = AssocTypeArg> {
        children(&self.0)
    }
}

impl AssocTypeArg {
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ImplType {
    /// The traits of `impl A + B`.
    pub fn bounds(&self) -> impl Iterator<Item = TypeBound> {
        child::<TypeBoundList>(&self.0).into_iter().flat_map(|l| children::<TypeBound>(&l.0))
    }
}

impl TypeBoundList {
    pub fn bounds(&self) -> impl Iterator<Item = TypeBound> {
        children(&self.0)
    }
}

impl TypeBound {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    /// `?Sized`
    pub fn is_maybe(&self) -> bool {
        has_token(&self.0, QUESTION)
    }
}

impl WhereClause {
    pub fn preds(&self) -> impl Iterator<Item = WherePred> {
        children(&self.0)
    }
}

impl WherePred {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn bounds(&self) -> impl Iterator<Item = TypeBound> {
        child::<TypeBoundList>(&self.0).into_iter().flat_map(|l| children::<TypeBound>(&l.0))
    }
}

/// A function or an associated type of a trait or an impl, in source order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Member {
    Fn(Fn),
    Type(AssocType),
}

fn members(parent: &SyntaxNode) -> impl Iterator<Item = Member> {
    parent.children().filter_map(|n| match n.kind() {
        FN => Fn::cast(n).map(Member::Fn),
        ASSOC_TYPE => AssocType::cast(n).map(Member::Type),
        _ => None,
    })
}

impl Trait {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    /// The traits after the colon of `trait Ord: Eq`.
    pub fn supertraits(&self) -> impl Iterator<Item = TypeBound> {
        child::<TypeBoundList>(&self.0).into_iter().flat_map(|l| children::<TypeBound>(&l.0))
    }
    pub fn where_clause(&self) -> Option<WhereClause> {
        child(&self.0)
    }
    pub fn fns(&self) -> impl Iterator<Item = Fn> {
        children(&self.0)
    }
    pub fn assoc_types(&self) -> impl Iterator<Item = AssocType> {
        children(&self.0)
    }
    /// `const NAME: Type = value;` inside the block.
    pub fn consts(&self) -> impl Iterator<Item = Const> {
        children(&self.0)
    }
    pub fn members(&self) -> impl Iterator<Item = Member> {
        members(&self.0)
    }
}

impl TypeAlias {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    /// The type the alias stands for, after `=`.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl AssocType {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    /// The type after `=`, which an impl gives and a trait does not.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    /// What a trait says of the type after `:`.
    pub fn bounds(&self) -> impl Iterator<Item = TypeBound> {
        child::<TypeBoundList>(&self.0).into_iter().flat_map(|list| children::<TypeBound>(&list.0))
    }
}

impl TraitRef {
    /// What was written before `for`. Only a path names a trait.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn path(&self) -> Option<Path> {
        match self.ty()? {
            Type::Path(p) => p.path(),
            _ => None,
        }
    }
}

impl DynType {
    pub fn bound(&self) -> Option<TypeBound> {
        child(&self.0)
    }
}

impl Struct {
    pub fn is_schema(&self) -> bool {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .any(|t| t.kind() == IDENT && t.text() == "schema")
    }
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    pub fn fields(&self) -> impl Iterator<Item = Field> {
        child::<FieldList>(&self.0).into_iter().flat_map(|l| children::<Field>(&l.0))
    }
    /// The fields of `struct Id(u32);`.
    pub fn tuple_fields(&self) -> Option<TupleFieldList> {
        child(&self.0)
    }
}

impl FieldList {
    pub fn fields(&self) -> impl Iterator<Item = Field> {
        children(&self.0)
    }
}

impl Field {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn schema_where(&self) -> Option<SchemaWhere> {
        child(&self.0)
    }
}

impl Enum {
    pub fn is_schema(&self) -> bool {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .any(|t| t.kind() == IDENT && t.text() == "schema")
    }
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    pub fn tag_clause(&self) -> Option<SchemaTagClause> {
        child(&self.0)
    }
    pub fn variants(&self) -> impl Iterator<Item = Variant> {
        child::<VariantList>(&self.0).into_iter().flat_map(|l| children::<Variant>(&l.0))
    }
}

impl SchemaNewtype {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn schema_where(&self) -> Option<SchemaWhere> {
        child(&self.0)
    }
}

impl SchemaWhere {
    pub fn constraints(&self) -> impl Iterator<Item = SchemaConstraint> {
        children(&self.0)
    }
}

impl SchemaConstraint {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
}

/// Tagging clause on a `schema enum`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagClauseKind {
    Untagged,
    Internal { tag: String },
    Adjacent { tag: String, content: String },
}

impl SchemaTagClause {
    pub fn kind(&self) -> Option<TagClauseKind> {
        let mut idents = self.0.children_with_tokens().filter_map(|e| e.into_token());
        let first = idents.find(|t| t.kind() == IDENT)?;
        if first.text() == "untagged" {
            return Some(TagClauseKind::Untagged);
        }
        if first.text() == "by" {
            let mut strings = self
                .0
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| t.kind() == STRING)
                .map(|t| unescape_string(t.text()).unwrap_or_default());
            let tag = strings.next()?;
            if let Some(content) = strings.next() {
                return Some(TagClauseKind::Adjacent { tag, content });
            }
            return Some(TagClauseKind::Internal { tag });
        }
        None
    }
}

impl OpenApiImport {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn path(&self) -> Option<String> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == STRING)?;
        unescape_string(tok.text()).ok()
    }
}

impl ApiDecl {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn info(&self) -> Option<ApiInfo> {
        child(&self.0)
    }
    pub fn securities(&self) -> impl Iterator<Item = ApiSecurity> {
        children(&self.0)
    }
    pub fn routes(&self) -> impl Iterator<Item = ApiRoute> {
        children(&self.0)
    }
}

impl ApiInfo {
    pub fn fields(&self) -> impl Iterator<Item = ApiInfoField> {
        children(&self.0)
    }
}

impl ApiInfoField {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn value(&self) -> Option<String> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == STRING)?;
        unescape_string(tok.text()).ok()
    }
}

impl ApiSecurity {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    /// Raw `(kind, options)` tokens: e.g. `("http", [("bearer", None), ("format", Some("JWT"))])`
    /// or `("api_key", [("header", Some("X-API-Key"))])`.
    #[allow(clippy::type_complexity)]
    pub fn spec(&self) -> Option<(String, Vec<(String, Option<String>)>)> {
        let mut toks = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia());
        // Skip `security`, then skip `:` (the `Name` child is a node, not a direct token)
        for t in toks.by_ref() {
            if t.kind() == COLON {
                break;
            }
        }
        let kind = toks.find(|t| t.kind() == IDENT)?.text().to_string();
        let mut opts = Vec::new();
        while let Some(t) = toks.next() {
            if t.kind() == IDENT {
                let key = t.text().to_string();
                let mut val = None;
                let rest: Vec<_> = toks.clone().take(2).collect();
                if rest.first().map(|x| x.kind()) == Some(COLON)
                    && rest.get(1).map(|x| x.kind()) == Some(STRING)
                {
                    toks.next(); // :
                    let s = toks.next().unwrap();
                    val = unescape_string(s.text()).ok();
                }
                opts.push((key, val));
            }
        }
        Some((kind, opts))
    }
}

impl ApiRoute {
    pub fn method(&self) -> Option<(String, crate::TextRange)> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == IDENT)?;
        Some((tok.text().to_string(), tok.text_range()))
    }
    pub fn path(&self) -> Option<(String, crate::TextRange)> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == STRING)?;
        Some((unescape_string(tok.text()).ok()?, tok.text_range()))
    }
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn params(&self) -> impl Iterator<Item = ApiParam> {
        child::<ApiParamList>(&self.0).into_iter().flat_map(|l| children::<ApiParam>(&l.0))
    }
    pub fn responses(&self) -> impl Iterator<Item = ApiResponse> {
        child::<ApiResponseList>(&self.0).into_iter().flat_map(|l| children::<ApiResponse>(&l.0))
    }
}

impl ApiParam {
    /// `path`, `query`, `header`, `cookie`, or `body`.
    pub fn kind(&self) -> Option<String> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == IDENT)?;
        Some(tok.text().to_string())
    }
    /// Optional explicit wire name (e.g. `"X-Request-Id"`).
    pub fn wire_name(&self) -> Option<String> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == STRING)?;
        unescape_string(tok.text()).ok()
    }
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn schema_where(&self) -> Option<SchemaWhere> {
        child(&self.0)
    }
}

impl ApiResponse {
    /// Status code text (`"200"`, `"404"`, or `"default"`) and its range.
    pub fn status(&self) -> Option<(String, crate::TextRange)> {
        let tok = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| matches!(t.kind(), INT | IDENT))?;
        Some((tok.text().to_string(), tok.text_range()))
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl Variant {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn tuple_fields(&self) -> Option<TupleFieldList> {
        child(&self.0)
    }
    pub fn record_fields(&self) -> Option<FieldList> {
        child(&self.0)
    }
    /// The value of `Name = value`.
    pub fn discriminant(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl TupleField {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl TupleFieldList {
    pub fn fields(&self) -> impl Iterator<Item = TupleField> {
        children::<TupleField>(&self.0)
    }
    pub fn types(&self) -> impl Iterator<Item = Type> {
        children::<TupleField>(&self.0).filter_map(|f| child::<Type>(&f.0))
    }
}

impl Impl {
    pub fn generic_params(&self) -> Option<GenericParams> {
        child(&self.0)
    }
    pub fn target(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn fns(&self) -> impl Iterator<Item = Fn> {
        children(&self.0)
    }
    /// The trait of `impl Trait for Type`.
    pub fn trait_ref(&self) -> Option<TraitRef> {
        child(&self.0)
    }
    /// `unchecked impl ..`: the impl says something the compiler cannot check.
    pub fn is_unchecked(&self) -> bool {
        has_token(&self.0, UNCHECKED_KW)
    }
    pub fn is_const(&self) -> bool {
        has_token(&self.0, CONST_KW)
    }
    /// `impl !Trait for Type`: the type does not implement the trait.
    pub fn is_negative(&self) -> bool {
        has_token(&self.0, BANG)
    }
    pub fn where_clause(&self) -> Option<WhereClause> {
        child(&self.0)
    }
    pub fn assoc_types(&self) -> impl Iterator<Item = AssocType> {
        children(&self.0)
    }
    /// `const NAME: Type = value;` inside the block.
    pub fn consts(&self) -> impl Iterator<Item = Const> {
        children(&self.0)
    }
    pub fn members(&self) -> impl Iterator<Item = Member> {
        members(&self.0)
    }
}

impl Static {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl Const {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl Use {
    pub fn tree(&self) -> Option<UseTree> {
        child(&self.0)
    }
}

impl UseTree {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    pub fn list(&self) -> Option<UseTreeList> {
        child(&self.0)
    }
    pub fn alias(&self) -> Option<Name> {
        child(&self.0)
    }
}

impl UseTreeList {
    pub fn trees(&self) -> impl Iterator<Item = UseTree> {
        children(&self.0)
    }
}

impl ExternBlock {
    pub fn abi(&self) -> Option<String> {
        token(&self.0, STRING).and_then(|t| crate::unescape_string(t.text()).ok())
    }
    pub fn fns(&self) -> impl Iterator<Item = Fn> {
        children(&self.0)
    }
}

// --- paths and types ------------------------------------------------------------------------

impl Path {
    pub fn segments(&self) -> impl Iterator<Item = PathSegment> {
        children(&self.0)
    }
}

impl PathSegment {
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
    /// Segment text: an identifier, `self` or `Self`.
    pub fn text(&self) -> Option<String> {
        if let Some(n) = self.name_ref() {
            return Some(n.text());
        }
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| matches!(t.kind(), SELF_KW | SELF_TYPE_KW))
            .map(|t| t.text().to_string())
    }
    pub fn generic_args(&self) -> Option<GenericArgs> {
        child(&self.0)
    }
}

impl PathType {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
}

impl RefType {
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl PtrType {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ArrayType {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn len(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl SliceType {
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    /// `[mut T]`
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
}

impl FnPtrType {
    pub fn params(&self) -> impl Iterator<Item = Type> {
        children(&self.0)
    }
    pub fn ret(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
}

// --- statements -----------------------------------------------------------------------------

impl LetStmt {
    pub fn pat(&self) -> Option<Pat> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn init(&self) -> Option<Expr> {
        child(&self.0)
    }
    /// `let pattern = value else { .. };`: the block that runs when the pattern does not
    /// match the value.
    pub fn else_block(&self) -> Option<BlockExpr> {
        let else_kw = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == ELSE_KW)?;
        self.0
            .children()
            .filter(|c| c.text_range().start() >= else_kw.text_range().end())
            .find_map(BlockExpr::cast)
    }
}

impl ExprStmt {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn has_semi(&self) -> bool {
        has_token(&self.0, SEMI)
    }
}

impl DeferStmt {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

// --- expressions ----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum LiteralKind {
    Int {
        value: u128,
        suffix: Option<String>,
    },
    Float {
        value: f64,
        suffix: Option<String>,
    },
    String(String),
    /// The bytes before the terminating NUL.
    CString(Vec<u8>),
    Char(char),
    Byte(u8),
    Bool(bool),
}

/// Parses the text of a literal token. Returns an error message for malformed literals.
pub fn parse_literal(kind: SyntaxKind, text: &str) -> Result<LiteralKind, String> {
    match kind {
        TRUE_KW => Ok(LiteralKind::Bool(true)),
        FALSE_KW => Ok(LiteralKind::Bool(false)),
        INT => {
            let clean: std::borrow::Cow<'_, str> = if text.contains('_') {
                std::borrow::Cow::Owned(text.chars().filter(|c| *c != '_').collect())
            } else {
                std::borrow::Cow::Borrowed(text)
            };
            let (digits, radix) = if let Some(rest) = clean.strip_prefix("0x") {
                (rest, 16)
            } else if let Some(rest) = clean.strip_prefix("0b") {
                (rest, 2)
            } else if let Some(rest) = clean.strip_prefix("0o") {
                (rest, 8)
            } else {
                (clean.as_ref(), 10)
            };
            let split = digits
                .char_indices()
                .find(|(_, c)| !c.is_digit(radix))
                .map_or(digits.len(), |(i, _)| i);
            let (num, suffix) = digits.split_at(split);
            let value = u128::from_str_radix(num, radix)
                .map_err(|_| "invalid integer literal".to_string())?;
            let suffix = if suffix.is_empty() { None } else { Some(suffix.to_string()) };
            Ok(LiteralKind::Int { value, suffix })
        }
        FLOAT => {
            let clean: std::borrow::Cow<'_, str> = if text.contains('_') {
                std::borrow::Cow::Owned(text.chars().filter(|c| *c != '_').collect())
            } else {
                std::borrow::Cow::Borrowed(text)
            };
            let (num, suffix) = match clean.strip_suffix("f32") {
                Some(n) => (n, Some("f32".to_string())),
                None => match clean.strip_suffix("f64") {
                    Some(n) => (n, Some("f64".to_string())),
                    None => (clean.as_ref(), None),
                },
            };
            let value: f64 = num.parse().map_err(|_| "invalid float literal".to_string())?;
            // a number too large to write down is not infinity: `f64::INFINITY` is
            if value.is_infinite()
                || (suffix.as_deref() == Some("f32") && (value as f32).is_infinite())
            {
                return Err(format!(
                    "literal out of range for `{}`",
                    suffix.as_deref().unwrap_or("f64")
                ));
            }
            Ok(LiteralKind::Float { value, suffix })
        }
        STRING => {
            if text.len() < 2 || !text.ends_with('"') {
                return Err("unterminated string literal".into());
            }
            Ok(LiteralKind::String(crate::unescape_string(text)?))
        }
        CSTRING => {
            if text.len() < 3 || !text.ends_with('"') {
                return Err("unterminated string literal".into());
            }
            Ok(LiteralKind::CString(crate::unescape_c_string(&text[1..])?))
        }
        CHAR | BYTE => {
            let body = if kind == BYTE { &text[1..] } else { text };
            if body.len() < 3 || !body.ends_with('\'') {
                return Err("unterminated character literal".into());
            }
            let inner = crate::unescape(&body[1..body.len() - 1])?;
            let mut chars = inner.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return Err("character literal must contain exactly one character".into());
            };
            if kind == BYTE {
                if !c.is_ascii() {
                    return Err("byte literal must be ASCII".into());
                }
                Ok(LiteralKind::Byte(c as u8))
            } else {
                Ok(LiteralKind::Char(c))
            }
        }
        _ => Err("not a literal".into()),
    }
}

impl Literal {
    pub fn token(&self) -> Option<SyntaxToken> {
        self.0.first_token()
    }
    pub fn kind(&self) -> Result<LiteralKind, String> {
        let t = self.token().ok_or("missing literal")?;
        parse_literal(t.kind(), t.text())
    }
}

impl PathExpr {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
}

impl StructExpr {
    pub fn path(&self) -> Option<Path> {
        child::<PathExpr>(&self.0).and_then(|p| p.path())
    }
    pub fn fields(&self) -> impl Iterator<Item = StructExprField> {
        child::<StructExprFieldList>(&self.0)
            .into_iter()
            .flat_map(|l| children::<StructExprField>(&l.0))
    }
    /// `..base` at the end of the field list: the value the fields not named are taken from.
    pub fn base(&self) -> Option<StructExprBase> {
        child::<StructExprFieldList>(&self.0).and_then(|l| child(&l.0))
    }
}

impl StructExprBase {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl StructExprField {
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl BlockExpr {
    pub fn stmts(&self) -> impl Iterator<Item = Stmt> {
        children(&self.0)
    }
    /// The trailing expression: the last child, if it is a bare expression.
    pub fn tail_expr(&self) -> Option<Expr> {
        self.0.children().last().and_then(Expr::cast)
    }
    pub fn r_brace(&self) -> Option<SyntaxToken> {
        token(&self.0, R_BRACE)
    }
}

impl UncheckedExpr {
    pub fn block(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
}

impl ConstBlockExpr {
    pub fn block(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
}

pub enum ElseBranch {
    Block(BlockExpr),
    If(IfExpr),
}

impl IfExpr {
    pub fn let_cond(&self) -> Option<LetCond> {
        child(&self.0)
    }
    /// The condition expression (absent for `if let`).
    pub fn cond(&self) -> Option<Expr> {
        if self.let_cond().is_some() {
            return None;
        }
        let first = self.0.children().next()?;
        // If the only expression child is the then-block, the condition is missing.
        let n_exprs = self.0.children().filter(|c| Expr::can_cast(c.kind())).count();
        let has_else = has_token(&self.0, ELSE_KW);
        let expected = if has_else { 3 } else { 2 };
        if n_exprs < expected && first.kind() == BLOCK_EXPR {
            return None;
        }
        Expr::cast(first)
    }
    pub fn then_branch(&self) -> Option<BlockExpr> {
        let else_tok = token(&self.0, ELSE_KW);
        self.0
            .children()
            .filter(|c| match &else_tok {
                Some(e) => c.text_range().end() <= e.text_range().start(),
                None => true,
            })
            .filter_map(BlockExpr::cast)
            .last()
    }
    pub fn else_branch(&self) -> Option<ElseBranch> {
        let else_tok = token(&self.0, ELSE_KW)?;
        let node =
            self.0.children().find(|c| c.text_range().start() >= else_tok.text_range().end())?;
        match node.kind() {
            BLOCK_EXPR => BlockExpr::cast(node).map(ElseBranch::Block),
            IF_EXPR => IfExpr::cast(node).map(ElseBranch::If),
            _ => None,
        }
    }
}

impl LetCond {
    pub fn pat(&self) -> Option<Pat> {
        child(&self.0)
    }
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl MatchExpr {
    pub fn scrutinee(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn arms(&self) -> impl Iterator<Item = MatchArm> {
        child::<MatchArmList>(&self.0).into_iter().flat_map(|l| children::<MatchArm>(&l.0))
    }
}

impl TupleType {
    pub fn types(&self) -> impl Iterator<Item = Type> {
        children(&self.0)
    }
}

impl ClosureType {
    pub fn params(&self) -> impl Iterator<Item = Type> {
        children(&self.0)
    }
    /// The word before the bars, `send` or `sync`, which says what the closure may be
    /// used for.
    /// The words the type starts with: `send`, `sync`, `once`, or `send once`.
    pub fn kind_words(&self) -> Vec<String> {
        let tokens = self.0.children_with_tokens().filter_map(|el| el.into_token());
        tokens.filter(|t| t.kind() == IDENT).map(|t| t.text().to_string()).collect()
    }
    pub fn ret(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
}

impl TupleExpr {
    pub fn exprs(&self) -> impl Iterator<Item = Expr> {
        children(&self.0)
    }
}

impl TuplePat {
    pub fn pats(&self) -> impl Iterator<Item = Pat> {
        children(&self.0)
    }
}

impl ClosureExpr {
    pub fn params(&self) -> impl Iterator<Item = ClosureParam> {
        children(&self.0)
    }
    pub fn ret(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
    pub fn body(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ClosureParam {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
}

impl MatchGuard {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl OrPat {
    pub fn pats(&self) -> impl Iterator<Item = Pat> {
        children(&self.0)
    }
}

impl RangePat {
    pub fn start(&self) -> Option<Pat> {
        child(&self.0)
    }
    pub fn end(&self) -> Option<Pat> {
        children(&self.0).nth(1)
    }
    pub fn is_inclusive(&self) -> bool {
        has_token(&self.0, DOT2EQ)
    }
}

impl MatchArm {
    pub fn guard(&self) -> Option<Expr> {
        child::<MatchGuard>(&self.0).and_then(|g| g.expr())
    }
    pub fn pat(&self) -> Option<Pat> {
        child(&self.0)
    }
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl WhileExpr {
    /// The `let pattern = value` of `while let`.
    pub fn let_cond(&self) -> Option<LetCond> {
        child(&self.0)
    }
    pub fn cond(&self) -> Option<Expr> {
        let mut exprs = children(&self.0);
        let first = exprs.next()?;
        exprs.next()?;
        Some(first)
    }
    pub fn body(&self) -> Option<BlockExpr> {
        self.0.children().filter_map(BlockExpr::cast).last()
    }
    pub fn label(&self) -> Option<String> {
        label_of(&self.0)
    }
}

impl LoopExpr {
    pub fn body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
    /// The name of the label in front, without its `'`.
    pub fn label(&self) -> Option<String> {
        label_of(&self.0)
    }
}

/// The name of the label among the tokens of a loop, `break` or `continue`, without its `'`.
fn label_of(node: &SyntaxNode) -> Option<String> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::LABEL)
        .map(|t| t.text()[1..].to_string())
}

impl BreakExpr {
    pub fn label(&self) -> Option<String> {
        label_of(&self.0)
    }
    /// The value of `break value`.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ContinueExpr {
    pub fn label(&self) -> Option<String> {
        label_of(&self.0)
    }
}

impl ForExpr {
    pub fn pat(&self) -> Option<Pat> {
        child(&self.0)
    }
    pub fn iterable(&self) -> Option<Expr> {
        let mut exprs = children(&self.0);
        let first = exprs.next()?;
        exprs.next()?;
        Some(first)
    }
    pub fn body(&self) -> Option<BlockExpr> {
        self.0.children().filter_map(BlockExpr::cast).last()
    }
    pub fn label(&self) -> Option<String> {
        label_of(&self.0)
    }
}

impl ReturnExpr {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Neg,
    Not,
    Deref,
}

impl PrefixExpr {
    pub fn op(&self) -> Option<UnaryOp> {
        match self.0.first_token()?.kind() {
            MINUS => Some(UnaryOp::Neg),
            BANG => Some(UnaryOp::Not),
            STAR => Some(UnaryOp::Deref),
            _ => None,
        }
    }
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Assign,
    /// Compound assignment such as `+=`; the payload is the arithmetic operator.
    AssignOp(ArithOp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

impl BinExpr {
    pub fn lhs(&self) -> Option<Expr> {
        // The left operand always precedes the operator token.
        let op = self.op_token()?;
        self.0
            .children()
            .filter(|c| c.text_range().end() <= op.text_range().start())
            .find_map(Expr::cast)
    }
    pub fn rhs(&self) -> Option<Expr> {
        let op = self.op_token()?;
        self.0
            .children()
            .filter(|c| c.text_range().start() >= op.text_range().end())
            .find_map(Expr::cast)
    }
    pub fn op_token(&self) -> Option<SyntaxToken> {
        self.0.children_with_tokens().filter_map(|e| e.into_token()).find(|t| !t.kind().is_trivia())
    }
    pub fn op(&self) -> Option<BinaryOp> {
        let mut toks = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia());
        let first = toks.next()?;
        Some(match first.kind() {
            PLUS => BinaryOp::Add,
            MINUS => BinaryOp::Sub,
            STAR => BinaryOp::Mul,
            SLASH => BinaryOp::Div,
            PERCENT => BinaryOp::Rem,
            AMP => BinaryOp::BitAnd,
            PIPE => BinaryOp::BitOr,
            CARET => BinaryOp::BitXor,
            SHL => BinaryOp::Shl,
            GT => match toks.next().map(|t| t.kind()) {
                Some(GT) => {
                    if toks.next().is_some_and(|t| t.kind() == EQ) {
                        BinaryOp::AssignOp(ArithOp::Shr)
                    } else {
                        BinaryOp::Shr
                    }
                }
                Some(EQ) => BinaryOp::Ge,
                Some(_) => BinaryOp::Shr,
                None => BinaryOp::Gt,
            },
            EQ2 => BinaryOp::Eq,
            NEQ => BinaryOp::Ne,
            LT => BinaryOp::Lt,
            LE => BinaryOp::Le,
            GE => BinaryOp::Ge,
            AMP2 => BinaryOp::And,
            PIPE2 => BinaryOp::Or,
            EQ => BinaryOp::Assign,
            PLUSEQ => BinaryOp::AssignOp(ArithOp::Add),
            MINUSEQ => BinaryOp::AssignOp(ArithOp::Sub),
            STAREQ => BinaryOp::AssignOp(ArithOp::Mul),
            SLASHEQ => BinaryOp::AssignOp(ArithOp::Div),
            PERCENTEQ => BinaryOp::AssignOp(ArithOp::Rem),
            AMPEQ => BinaryOp::AssignOp(ArithOp::BitAnd),
            PIPEEQ => BinaryOp::AssignOp(ArithOp::BitOr),
            CARETEQ => BinaryOp::AssignOp(ArithOp::BitXor),
            SHLEQ => BinaryOp::AssignOp(ArithOp::Shl),
            _ => return None,
        })
    }
}

impl CallExpr {
    pub fn callee(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn arg_list(&self) -> Option<ArgList> {
        child(&self.0)
    }
    pub fn args(&self) -> impl Iterator<Item = Expr> {
        self.arg_list().into_iter().flat_map(|l| children::<Expr>(&l.0))
    }
}

impl ArgList {
    pub fn args(&self) -> impl Iterator<Item = Expr> {
        children(&self.0)
    }
}

impl MethodCallExpr {
    pub fn receiver(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
    pub fn generic_args(&self) -> Option<GenericArgs> {
        child(&self.0)
    }
    pub fn arg_list(&self) -> Option<ArgList> {
        child(&self.0)
    }
    pub fn args(&self) -> impl Iterator<Item = Expr> {
        self.arg_list().into_iter().flat_map(|l| children::<Expr>(&l.0))
    }
}

impl FieldExpr {
    pub fn receiver(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
}

impl IndexExpr {
    pub fn base(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn index(&self) -> Option<Expr> {
        children(&self.0).nth(1)
    }
}

impl CastExpr {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl TryExpr {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn question(&self) -> Option<SyntaxToken> {
        token(&self.0, QUESTION)
    }
}

impl RefExpr {
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ParenExpr {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ArrayExpr {
    pub fn exprs(&self) -> impl Iterator<Item = Expr> {
        children(&self.0)
    }
    /// `[value; len]` form.
    pub fn is_repeat(&self) -> bool {
        has_token(&self.0, SEMI)
    }
}

impl RangeExpr {
    fn dots(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| matches!(t.kind(), DOT2 | DOT2EQ))
    }
    /// The bound before the dots; `..n` has none.
    pub fn start(&self) -> Option<Expr> {
        let dots = self.dots()?;
        self.0
            .children()
            .filter(|c| c.text_range().end() <= dots.text_range().start())
            .find_map(Expr::cast)
    }
    /// The bound after the dots; `n..` has none.
    pub fn end(&self) -> Option<Expr> {
        let dots = self.dots()?;
        self.0
            .children()
            .filter(|c| c.text_range().start() >= dots.text_range().end())
            .find_map(Expr::cast)
    }
    pub fn is_inclusive(&self) -> bool {
        has_token(&self.0, DOT2EQ)
    }
}

// --- patterns -------------------------------------------------------------------------------

impl LiteralPat {
    pub fn is_negative(&self) -> bool {
        has_token(&self.0, MINUS)
    }
    pub fn kind(&self) -> Result<LiteralKind, String> {
        let t = self
            .0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind().is_literal())
            .ok_or("missing literal")?;
        parse_literal(t.kind(), t.text())
    }
}

impl IdentPat {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, MUT_KW)
    }
}

impl PathPat {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
}

impl TupleStructPat {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    pub fn pats(&self) -> impl Iterator<Item = Pat> {
        children(&self.0)
    }
}

impl RecordPat {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    pub fn fields(&self) -> impl Iterator<Item = RecordPatField> {
        children(&self.0)
    }
    pub fn has_rest(&self) -> bool {
        child::<RestPat>(&self.0).is_some()
    }
}

impl RecordPatField {
    pub fn name_ref(&self) -> Option<NameRef> {
        child(&self.0)
    }
    pub fn pat(&self) -> Option<Pat> {
        child(&self.0)
    }
}

/// Name of an item, if it has one.
pub fn item_name(item: &Item) -> Option<String> {
    match item {
        Item::Fn(it) => name_text(it.syntax()),
        Item::Struct(it) => name_text(it.syntax()),
        Item::Enum(it) => name_text(it.syntax()),
        Item::Const(it) => name_text(it.syntax()),
        Item::Static(it) => name_text(it.syntax()),
        Item::Trait(it) => name_text(it.syntax()),
        Item::TypeAlias(it) => name_text(it.syntax()),
        Item::SchemaNewtype(it) => name_text(it.syntax()),
        Item::ApiDecl(it) => name_text(it.syntax()),
        Item::OpenApiImport(it) => name_text(it.syntax()),
        Item::Impl(_) | Item::Use(_) | Item::ExternBlock(_) => None,
    }
}
