//! What one file declares and names, read from its syntax alone.
//!
//! Names are not resolved: a name that is written anywhere it could mean an item counts as a
//! use of every item of that name. So a use is never missed, whether it is in code that this
//! target does not compile, in a generic function or in a function that does not compile,
//! at the price of staying silent about an item that shares its name with a used one. A file
//! is read again only when it changes.

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use ebe_sema::ty::Span;
use ebe_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, WalkEvent, ast};

/// A set of names, held as their hashes: a project writes hundreds of thousands, and they are
/// only ever asked about. Two names with one hash would at worst silence a warning.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Names(Keys);

/// A set of `Names::key`s.
pub(crate) type Keys = HashSet<u64, BuildHasherDefault<Hashed>>;

/// The set holds hashes already.
#[derive(Default)]
pub(crate) struct Hashed(u64);

impl Hasher for Hashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0 = bytes.iter().fold(self.0, |h, b| (h << 8) | u64::from(*b));
    }

    fn write_u64(&mut self, hash: u64) {
        self.0 = hash;
    }
}

impl Names {
    /// What a name is held as, for one asked about more than once.
    pub(crate) fn key(name: &str) -> u64 {
        // FNV-1a
        name.bytes()
            .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    pub(crate) fn insert(&mut self, name: &str) {
        self.0.insert(Names::key(name));
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.0.remove(&Names::key(name));
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.has(Names::key(name))
    }

    pub(crate) fn has(&self, key: u64) -> bool {
        self.0.contains(&key)
    }

    pub(crate) fn extend(&mut self, other: &Names) {
        self.0.extend(other.0.iter().copied());
    }
}

/// The names a piece of code writes, by how it writes them, which says what they can mean.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Mentions {
    /// `name`: a free item.
    pub bare: Names,
    /// `.name`: a method or a field.
    pub member: Names,
    /// `a::name`: a free item of a package, a method or a variant.
    pub path: Names,
}

impl Mentions {
    pub(crate) fn extend(&mut self, other: &Mentions) {
        self.bare.extend(&other.bare);
        self.member.extend(&other.member);
        self.path.extend(&other.path);
    }

    pub(crate) fn names(&self, name: &str) -> bool {
        self.bare.contains(name) || self.path.contains(name) || self.member.contains(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Fn,
    Method,
    Struct,
    Enum,
    Const,
    Static,
    Trait,
    TypeAlias,
    /// What an impl of a trait holds: used when the trait and the type are.
    ImplMember,
}

impl Kind {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Kind::Fn => "function",
            Kind::Method | Kind::ImplMember => "method",
            Kind::Struct => "struct",
            Kind::Enum => "enum",
            Kind::Const => "constant",
            Kind::Static => "static",
            Kind::Trait => "trait",
            Kind::TypeAlias => "type alias",
        }
    }

    pub(crate) fn is_type(self) -> bool {
        matches!(self, Kind::Struct | Kind::Enum | Kind::TypeAlias)
    }
}

/// A field or a variant.
#[derive(Debug)]
pub(crate) struct Member {
    pub name: String,
    pub span: Span,
    /// It has an attribute, which may give it a use that the code does not show.
    pub marked: bool,
}

#[derive(Debug)]
pub(crate) struct Item {
    pub kind: Kind,
    pub name: String,
    /// `Names::key` of the name, and of the owner's.
    pub key: u64,
    pub owner_key: Option<u64>,
    pub span: Span,
    pub public: bool,
    /// Used whatever names it: a test, an export, a `main`, or an item that says it is kept.
    pub root: bool,
    /// The type of the impl it is in.
    pub owner: Option<String>,
    /// The trait of that impl.
    pub of_trait: Option<String>,
    /// The fields of a struct, or the variants of an enum.
    pub members: Vec<Member>,
    /// The methods and constants a trait declares, any of which makes it used.
    pub methods: Vec<String>,
    /// How the type is used is not all in the code: reflection, C, the layout of memory.
    pub opaque: bool,
    pub mentions: Mentions,
    /// The names in what another package sees of a public item.
    pub signature: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Facts with one number say the same, wherever in the file each thing is written.
    pub shape: u64,
    pub items: Vec<Item>,
    /// What is named outside any item, and by code that always counts.
    pub always: Mentions,
    /// Fields whose values are read somewhere, by name.
    pub read: Names,
    /// Names written where a value can be made: everywhere but in patterns.
    pub values: Names,
    /// The structs built from another value of the same, `S { .., ..base }`.
    pub updated: HashSet<String>,
    /// The types named in `extern` blocks and behind raw pointers.
    pub raw: HashSet<String>,
    /// `use a::b as c`: `c` names `b`.
    pub aliases: Vec<(String, String)>,
    /// `E::from_number`, which makes any variant of `E`.
    pub numbered: HashSet<String>,
    /// What code under a `#[cfg]` names, which this target may leave out.
    pub conditional: Mentions,
    /// Such code has a `?`, which can construct a variant without naming it.
    pub conditional_try: bool,
}

impl Facts {
    /// Gives these the number of `old` if nothing but places differs, or a new one. Most
    /// edits of a body write no name that the file did not write before.
    pub(crate) fn number(&mut self, old: Option<&Facts>) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let item = |a: &Item, b: &Item| {
            (a.kind, &a.name, a.public, a.root, a.opaque)
                == (b.kind, &b.name, b.public, b.root, b.opaque)
                && (&a.owner, &a.of_trait, &a.methods, &a.signature)
                    == (&b.owner, &b.of_trait, &b.methods, &b.signature)
                && a.mentions == b.mentions
        };
        let same = old.filter(|old| {
            self.items.len() == old.items.len()
                && self.items.iter().zip(&old.items).all(|(a, b)| item(a, b))
                && (&self.always, &self.read, &self.values) == (&old.always, &old.read, &old.values)
                && (&self.updated, &self.raw, &self.aliases)
                    == (&old.updated, &old.raw, &old.aliases)
                && (&self.numbered, &self.conditional) == (&old.numbered, &old.conditional)
                && self.conditional_try == old.conditional_try
        });
        self.shape = same.map_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed), |old| old.shape);
    }
}

pub(crate) fn read(text: &str, root: &SyntaxNode) -> Facts {
    let mut facts = Facts::default();
    if text.contains("```") {
        doc_examples(root, &mut facts.always);
    }
    for node in root.children() {
        match node.kind() {
            SyntaxKind::FN => item(&mut facts, &node, Kind::Fn, None, None, false),
            SyntaxKind::STRUCT => item(&mut facts, &node, Kind::Struct, None, None, false),
            SyntaxKind::ENUM => item(&mut facts, &node, Kind::Enum, None, None, false),
            SyntaxKind::CONST => item(&mut facts, &node, Kind::Const, None, None, false),
            SyntaxKind::STATIC => item(&mut facts, &node, Kind::Static, None, None, false),
            SyntaxKind::TYPE_ALIAS => item(&mut facts, &node, Kind::TypeAlias, None, None, false),
            SyntaxKind::TRAIT => item(&mut facts, &node, Kind::Trait, None, None, false),
            SyntaxKind::IMPL => impl_block(&mut facts, &node),
            SyntaxKind::USE => use_decl(&mut facts, &node),
            kind => {
                let mut always = Mentions::default();
                walk(&mut facts, &node, &mut always, None);
                if kind == SyntaxKind::EXTERN_BLOCK {
                    let idents = tokens(&node).filter(|t| t.kind() == SyntaxKind::IDENT);
                    facts.raw.extend(idents.map(|t| t.text().to_string()));
                }
                facts.always.extend(&always);
            }
        }
    }
    facts
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens().filter_map(|e| e.into_token()).filter(|t| !t.kind().is_trivia())
}

fn name_of(node: &SyntaxNode) -> Option<SyntaxToken> {
    let name = node.children().find(|n| n.kind() == SyntaxKind::NAME)?;
    tokens(&name).next()
}

fn span(token: &SyntaxToken) -> Span {
    let range = token.text_range();
    (range.start().into(), range.end().into())
}

fn attrs(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    node.children().filter(|n| n.kind() == SyntaxKind::ATTR)
}

fn attr_name(attr: &SyntaxNode) -> Option<String> {
    let name = attr.children().find(|n| n.kind() == SyntaxKind::NAME_REF)?;
    tokens(&name).next().map(|t| t.text().to_string())
}

fn conditional(node: &SyntaxNode) -> bool {
    attrs(node).any(|a| attr_name(&a).as_deref() == Some("cfg"))
}

/// Whether an attribute says the item is used in a way the code does not show, or is kept on
/// purpose. What a kept item uses is used too.
fn keeps(node: &SyntaxNode) -> bool {
    attrs(node).any(|attr| match attr_name(&attr).as_deref() {
        Some("test" | "export" | "thread_local" | "reflect" | "points_into_self" | "builtin") => {
            true
        }
        Some("allow") => {
            tokens(&attr).map(|t| t.text().to_string()).collect::<String>().contains("dead-code")
        }
        _ => false,
    })
}

/// The item is described to reflection or to C, or laid out on purpose.
fn opaque(node: &SyntaxNode) -> bool {
    let attributed = attrs(node)
        .any(|a| matches!(attr_name(&a).as_deref(), Some("reflect" | "simd" | "keep_order")));
    // `schema struct`, `schema enum`
    attributed
        || node.children_with_tokens().filter_map(|e| e.into_token()).any(|t| t.text() == "schema")
}

/// Takes in all that `node` writes: what it names goes to `mentions`, the rest to the file.
/// `own` is the name of the item itself, which is no use of it.
///
/// One pass over the tree, keeping the nodes around the token at hand, since this is most of
/// what the analysis costs.
fn walk(facts: &mut Facts, node: &SyntaxNode, mentions: &mut Mentions, own: Option<&SyntaxToken>) {
    let mut before: [Option<SyntaxToken>; 2] = [None, None];
    // the nodes around, innermost last, each with whether it is under a `#[cfg]`
    let mut around: Vec<(SyntaxKind, bool)> = Vec::new();
    for event in node.preorder_with_tokens() {
        let element = match event {
            WalkEvent::Enter(element) => element,
            WalkEvent::Leave(element) => {
                if element.as_node().is_some() {
                    around.pop();
                }
                continue;
            }
        };
        let under_cfg = around.last().is_some_and(|(_, cfg)| *cfg);
        let token = match element {
            NodeOrToken::Node(child) => {
                if child.kind() == SyntaxKind::ATTR
                    && attr_name(&child).as_deref() == Some("cfg")
                    && let Some(of) = around.last_mut()
                {
                    of.1 = true;
                }
                around.push((child.kind(), under_cfg));
                enter(facts, &child);
                continue;
            }
            NodeOrToken::Token(token) if token.kind().is_trivia() => continue,
            NodeOrToken::Token(token) => token,
        };
        if under_cfg {
            match token.kind() {
                SyntaxKind::IDENT => facts.conditional.bare.insert(token.text()),
                SyntaxKind::QUESTION => facts.conditional_try = true,
                _ => {}
            }
        }
        if token.kind() == SyntaxKind::IDENT && Some(&token) != own {
            identifier(facts, &token, &around, before[1].as_ref(), before[0].as_ref(), mentions);
        } else if token.kind() == SyntaxKind::STRING
            && around.iter().any(|(kind, _)| *kind == SyntaxKind::ATTR)
        {
            // an attribute may name a function in text
            words(token.text(), mentions);
        }
        before = [before[1].take(), Some(token)];
    }
}

/// What a node says by its kind.
fn enter(facts: &mut Facts, node: &SyntaxNode) {
    match node.kind() {
        SyntaxKind::PTR_TYPE => {
            let idents = tokens(node).filter(|t| t.kind() == SyntaxKind::IDENT);
            facts.raw.extend(idents.map(|t| t.text().to_string()));
        }
        SyntaxKind::STRUCT_EXPR_BASE => {
            if let Some(built) = node.ancestors().find(|n| n.kind() == SyntaxKind::STRUCT_EXPR) {
                let path = tokens(&built).take_while(|t| t.kind() != SyntaxKind::L_BRACE);
                facts.updated.extend(
                    path.filter(|t| t.kind() != SyntaxKind::COLON2).map(|t| t.text().to_string()),
                );
            }
        }
        SyntaxKind::FIELD_EXPR if !assigned(node) => {
            if let Some(name) = node.last_token() {
                facts.read.insert(name.text());
            }
        }
        SyntaxKind::RECORD_PAT_FIELD => {
            if let Some(name) = tokens(node).find(|t| t.kind() == SyntaxKind::IDENT) {
                facts.read.insert(name.text());
            }
        }
        _ => {}
    }
}

/// Whether the field expression is what a plain `=` writes to.
fn assigned(field: &SyntaxNode) -> bool {
    let mut at = field.clone();
    while let Some(parent) = at.parent() {
        match parent.kind() {
            SyntaxKind::PAREN_EXPR => at = parent,
            SyntaxKind::BIN_EXPR => {
                return parent.first_child().as_ref() == Some(&at)
                    && parent.children_with_tokens().any(|e| e.kind() == SyntaxKind::EQ);
            }
            _ => return false,
        }
    }
    false
}

fn identifier(
    facts: &mut Facts,
    token: &SyntaxToken,
    around: &[(SyntaxKind, bool)],
    previous: Option<&SyntaxToken>,
    qualifier: Option<&SyntaxToken>,
    mentions: &mut Mentions,
) {
    let name = token.text();
    let mut outward = around.iter().rev().map(|(kind, _)| *kind);
    // the names that fields, variants and parameters are declared by use nothing
    let declares = outward.next() == Some(SyntaxKind::NAME)
        && matches!(
            outward.next(),
            Some(
                SyntaxKind::FIELD
                    | SyntaxKind::VARIANT
                    | SyntaxKind::PARAM
                    | SyntaxKind::GENERIC_PARAM
            )
        );
    if declares {
        return;
    }
    let pattern = around.iter().rev().take(6).any(|(kind, _)| {
        matches!(
            kind,
            SyntaxKind::IDENT_PAT
                | SyntaxKind::PATH_PAT
                | SyntaxKind::TUPLE_STRUCT_PAT
                | SyntaxKind::RECORD_PAT
        )
    });
    if !pattern {
        facts.values.insert(name);
    }
    match previous.map(SyntaxToken::kind) {
        Some(SyntaxKind::DOT) => mentions.member.insert(name),
        Some(SyntaxKind::COLON2) => {
            if name == "from_number"
                && let Some(qualifier) = qualifier
            {
                facts.numbered.insert(qualifier.text().to_string());
            }
            mentions.path.insert(name)
        }
        _ => mentions.bare.insert(name),
    };
}

fn words(text: &str, mentions: &mut Mentions) {
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()) {
        mentions.bare.insert(word);
        mentions.path.insert(word);
        mentions.member.insert(word);
    }
}

/// The examples in doc comments are tests, which use what they show.
fn doc_examples(root: &SyntaxNode, mentions: &mut Mentions) {
    let mut fenced = false;
    for token in root.descendants_with_tokens().filter_map(|e| e.into_token()) {
        if token.kind() != SyntaxKind::COMMENT {
            continue;
        }
        let Some(text) =
            token.text().strip_prefix("///").or_else(|| token.text().strip_prefix("//!"))
        else {
            continue;
        };
        if text.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if fenced {
            words(text, mentions);
        }
    }
}

fn item(
    facts: &mut Facts,
    node: &SyntaxNode,
    kind: Kind,
    owner: Option<&str>,
    of_trait: Option<&str>,
    kept: bool,
) {
    let Some(token) = name_of(node) else { return };
    let name = token.text().to_string();
    let mut mentions = Mentions::default();
    walk(facts, node, &mut mentions, Some(&token));
    // This target may leave the item out, and what it uses is used where it is compiled.
    if conditional(node) || node.parent().is_some_and(|parent| conditional(&parent)) {
        let mut used = Mentions::default();
        used.extend(&mentions);
        used.bare.remove(&name);
        used.path.remove(&name);
        facts.always.extend(&used);
    }
    let public = node.children().any(|n| n.kind() == SyntaxKind::VISIBILITY);
    let lists = [SyntaxKind::FIELD_LIST, SyntaxKind::VARIANT_LIST];
    let members = node
        .children()
        .filter(|n| lists.contains(&n.kind()))
        .flat_map(|list| list.children())
        .filter(|n| matches!(n.kind(), SyntaxKind::FIELD | SyntaxKind::VARIANT))
        .filter_map(|member| {
            let token = name_of(&member)?;
            Some(Member {
                name: token.text().to_string(),
                span: span(&token),
                marked: attrs(&member).any(|a| attr_name(&a).as_deref() != Some("allow")),
            })
        })
        .collect();
    let methods = match kind {
        Kind::Trait => node
            .descendants()
            .filter(|n| matches!(n.kind(), SyntaxKind::FN | SyntaxKind::CONST))
            .filter_map(|f| name_of(&f).map(|t| t.text().to_string()))
            .collect(),
        _ => Vec::new(),
    };
    let signature = match public {
        false => Vec::new(),
        true if kind.is_type() => vec![name.clone()],
        true => node
            .children()
            .filter(|n| {
                n.kind() != SyntaxKind::BLOCK_EXPR
                    && n.kind() != SyntaxKind::ATTR
                    && n.kind() != SyntaxKind::NAME
            })
            .flat_map(|n| n.descendants_with_tokens())
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == SyntaxKind::IDENT)
            .map(|t| t.text().to_string())
            .collect(),
    };
    let root = kept
        || keeps(node)
        || opaque(node)
        || name.starts_with('_')
        || (kind == Kind::Fn && name == "main");
    facts.items.push(Item {
        kind,
        root,
        span: span(&token),
        public,
        key: Names::key(&name),
        owner_key: owner.map(Names::key),
        owner: owner.map(str::to_string),
        of_trait: of_trait.map(str::to_string),
        members,
        methods,
        opaque: opaque(node),
        mentions,
        signature,
        name,
    });
}

/// The name a type or a trait is written with, without its packages and arguments: `Vec` of
/// `core::Vec<T>`. `None` for a type that no item declares, such as `[T]`.
fn last_name(node: &SyntaxNode) -> Option<String> {
    let mut depth = 0;
    let mut name = None;
    for token in tokens(node) {
        match token.kind() {
            SyntaxKind::LT => depth += 1,
            SyntaxKind::GT => depth -= 1,
            SyntaxKind::IDENT if depth == 0 => name = Some(token.text().to_string()),
            _ => {}
        }
    }
    name
}

fn impl_block(facts: &mut Facts, node: &SyntaxNode) {
    let Some(block) = ast::Impl::cast(node.clone()) else { return };
    let owner = block
        .target()
        .filter(|t| t.syntax().kind() == SyntaxKind::PATH_TYPE)
        .and_then(|t| last_name(t.syntax()));
    let of_trait = block.trait_ref().and_then(|t| last_name(t.syntax()));
    // What the header names counts, but for the trait and the type themselves: an impl is no
    // use of either.
    let mut header = Mentions::default();
    let kept = keeps(node);
    for child in node.children() {
        match child.kind() {
            SyntaxKind::FN | SyntaxKind::CONST => {
                let kind = match (&of_trait, child.kind()) {
                    (Some(_), _) => Kind::ImplMember,
                    (None, SyntaxKind::FN) => Kind::Method,
                    (None, _) => Kind::Const,
                };
                item(facts, &child, kind, owner.as_deref(), of_trait.as_deref(), kept);
            }
            _ => walk(facts, &child, &mut header, None),
        }
    }
    for name in [&owner, &of_trait].into_iter().flatten() {
        header.bare.remove(name);
        header.path.remove(name);
    }
    facts.always.extend(&header);
}

fn use_decl(facts: &mut Facts, node: &SyntaxNode) {
    let all: Vec<SyntaxToken> = tokens(node).collect();
    for window in all.windows(3) {
        // `use Mode::On;` names `Mode`; an import alone uses nothing it brings in
        if window[0].kind() == SyntaxKind::IDENT && window[1].kind() == SyntaxKind::COLON2 {
            facts.always.path.insert(window[0].text());
        }
        if window[1].kind() == SyntaxKind::AS_KW {
            facts.aliases.push((window[2].text().to_string(), window[0].text().to_string()));
        }
    }
}
