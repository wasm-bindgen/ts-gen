//! `dom/dom.tw` is TypeScript's `lib.dom.d.ts` lowered against std, as a
//! fixture of `tests/fixtures/` is, `dom/dom.d.ts` its fixture. What
//! TypeScript doesn't write is stated on the parse first, joined by name:
//! the width the WebIDL of `dom/webref-<version>/` gives a number, which
//! interfaces it lets `new` construct and with how few arguments, what it
//! declares `readonly`, its constants as statics, which interfaces are no
//! dictionaries, what throws, which is what
//! `dom/throws.txt` lists and nothing else, and which arrays a callee
//! may be lent as views of the caller's memory, which is what
//! `dom/views.txt` lists and nothing else. The IR is checked in, headed
//! by what was stated and what wasn't. To regenerate it:
//!
//! ```sh
//! BLESS=1 cargo test --test dom
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use ts_gen::context::{GlobalContext, TypeId};
use ts_gen::ir::{
    AbiScalar, ConstructorMember, InterfaceClassification, Member, Module, Param, SliceModeHint,
    StaticGetterMember, Throws, TypeKind, TypeRef,
};
use ts_gen::parse::classify::classify_interface;

mod common;
use common::root;

const WEBREF: &str = "3.88.3";
const WEEDLE: &str = "0.14.0";

/// A WebIDL type, as far as a number is read through it.
#[derive(Clone, Debug)]
enum Ty {
    /// A numeric type, by its WebIDL name.
    Number(&'static str),
    /// A typedef, or a name that is none.
    Named(String),
    Nullable(Box<Ty>),
    /// `sequence<T>`, `async_sequence<T>`, `FrozenArray<T>`,
    /// `ObservableArray<T>` or a variadic argument.
    List(Box<Ty>),
    Promise(Box<Ty>),
    /// A union or a record, as the types it holds.
    Holds(Vec<Ty>),
    Other,
}

/// Where a WebIDL type is written.
#[derive(Clone, Debug)]
enum Slot {
    /// An attribute, or a dictionary's field.
    Property {
        name: String,
        is_static: bool,
        /// What a write to it does, where the attribute is `readonly`.
        write: Option<Readonly>,
    },
    Return {
        operation: String,
        is_static: bool,
    },
    Argument {
        operation: String,
        is_static: bool,
        name: String,
    },
    ConstructorArgument {
        name: String,
    },
    Constant {
        name: String,
    },
    /// A site of no name, as what it is.
    Unnamed(&'static str),
}

/// What a write to a `readonly` attribute does, by the extended attribute
/// that says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readonly {
    /// `[PutForwards=name]`: it is a write to the attribute `name` of the
    /// value read.
    Forwards,
    /// `[Replaceable]`: the property is redefined as the value written,
    /// whatever it is.
    Replaceable,
    /// `[LegacyUnforgeable]`: nothing, and nothing redefines it.
    Unforgeable,
    /// Nothing, or a `TypeError` in strict code.
    Plain,
}

impl Readonly {
    fn describe(self) -> &'static str {
        match self {
            Readonly::Forwards => "`[PutForwards]`",
            Readonly::Replaceable => "`[Replaceable]`",
            Readonly::Unforgeable => "`[LegacyUnforgeable]`",
            Readonly::Plain => "no extended attribute",
        }
    }
}

const UNHELD: &str = "a constant whose value its width doesn't hold";
const INDEX_KEY: &str = "an index signature's key, which lowers as `u32`";
const INDEX_VALUE: &str = "an index signature's value";
const ITERATION: &str = "an iterable, maplike or setlike declaration";
const CALLBACK: &str = "a callback function, a call signature the parse doesn't keep";
const HELD: &str = "WebIDL holds the number in a union or a record";
const UNDECLARED: &str = "TypeScript declares no class or interface of the name";
const AMBIGUOUS: &str = "TypeScript declares the name more than once";
const NO_MEMBER: &str = "the TypeScript declaration has no such member";
const NO_PARAMETER: &str = "the TypeScript member has no parameter of the name";
const CONFLICT: &str = "WebIDL gives the one TypeScript site several widths";
const UNREACHED: &str = "TypeScript holds the number in a union, an `Iterable<>` or a literal";
const UNSTATED: &str = "TypeScript writes an alias whose typedef states no such width";
const DISAGREES: &str = "TypeScript writes an alias of another width";

struct Site {
    /// The interface, dictionary or namespace, by its path in JS.
    container: String,
    /// Whether the container is a namespace, whose members are functions
    /// and variables.
    in_namespace: bool,
    slot: Slot,
    ty: Ty,
}

/// A definition the parser stopped at.
struct Unparsed {
    file: String,
    text: String,
}

struct Idl {
    sites: Vec<Site>,
    typedefs: BTreeMap<String, Ty>,
    unparsed: Vec<Unparsed>,
    /// Each interface by its path in JS, with the fewest arguments a
    /// constructor of it requires, if `new` constructs it:
    /// `[HTMLConstructor]` is the constructor of a custom element alone.
    interfaces: BTreeMap<String, Option<usize>>,
    /// Each `[LegacyFactoryFunction]`, a constructor, by its name, with
    /// the fewest arguments it requires.
    factories: BTreeMap<String, usize>,
    /// `Window` and the mixins it includes: their members are the globals.
    globals: BTreeSet<String>,
    /// Each `interface mixin`.
    mixins: BTreeSet<String>,
}

/// The typed sites, typedefs and interfaces of every `.idl` file of `dir`.
fn read_idl(dir: &Path) -> Idl {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "idl"))
        .collect();
    files.sort();
    let files = files.iter().map(|path| {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        (file, std::fs::read_to_string(path).unwrap())
    });
    parse_idl(&files.collect::<Vec<_>>())
}

/// The typed sites, typedefs and interfaces of `files`, each a name and
/// its WebIDL. All that reads weedle's AST is here.
fn parse_idl(files: &[(String, String)]) -> Idl {
    use weedle::argument::{Argument, ArgumentList};
    use weedle::attribute::{ExtendedAttribute, ExtendedAttributeList, IdentifierOrString};
    use weedle::dictionary::DictionaryMember;
    use weedle::interface::{
        AsyncIterableInterfaceMember, InterfaceMember, IterableInterfaceMember,
        StringifierOrInheritOrStatic, StringifierOrStatic,
    };
    use weedle::mixin::MixinMember;
    use weedle::namespace::NamespaceMember;
    use weedle::types::{
        AttributedType, ConstType, FloatingPointType, IntegerType, MayBeNull, NonAnyType,
        SingleType, Type, UnionMemberType, UnionType,
    };
    use weedle::{Definition, Parse};

    fn nullable(null: bool, ty: Ty) -> Ty {
        match null {
            true => Ty::Nullable(Box::new(ty)),
            false => ty,
        }
    }

    fn integer(t: &IntegerType) -> &'static str {
        match t {
            IntegerType::LongLong(t) if t.unsigned.is_some() => "unsigned long long",
            IntegerType::LongLong(_) => "long long",
            IntegerType::Long(t) if t.unsigned.is_some() => "unsigned long",
            IntegerType::Long(_) => "long",
            IntegerType::Short(t) if t.unsigned.is_some() => "unsigned short",
            IntegerType::Short(_) => "short",
        }
    }

    fn float(t: &FloatingPointType) -> &'static str {
        match t {
            FloatingPointType::Float(t) if t.unrestricted.is_some() => "unrestricted float",
            FloatingPointType::Float(_) => "float",
            FloatingPointType::Double(t) if t.unrestricted.is_some() => "unrestricted double",
            FloatingPointType::Double(_) => "double",
        }
    }

    fn list(null: bool, of: &AttributedType) -> Ty {
        nullable(null, Ty::List(Box::new(ty(&of.type_))))
    }

    fn non_any(t: &NonAnyType) -> Ty {
        match t {
            NonAnyType::Promise(p) => Ty::Promise(Box::new(ty(&p.generics.body))),
            NonAnyType::Integer(t) => nullable(t.q_mark.is_some(), Ty::Number(integer(&t.type_))),
            NonAnyType::FloatingPoint(t) => {
                nullable(t.q_mark.is_some(), Ty::Number(float(&t.type_)))
            }
            NonAnyType::Byte(t) => nullable(t.q_mark.is_some(), Ty::Number("byte")),
            NonAnyType::Octet(t) => nullable(t.q_mark.is_some(), Ty::Number("octet")),
            NonAnyType::Sequence(t) => list(t.q_mark.is_some(), &t.type_.generics.body),
            NonAnyType::AsyncSequence(t) => list(t.q_mark.is_some(), &t.type_.generics.body),
            NonAnyType::FrozenArrayType(t) => list(t.q_mark.is_some(), &t.type_.generics.body),
            NonAnyType::ObservableArrayType(t) => list(t.q_mark.is_some(), &t.type_.generics.body),
            NonAnyType::RecordType(t) => nullable(
                t.q_mark.is_some(),
                Ty::Holds(vec![ty(&t.type_.generics.body.2.type_)]),
            ),
            NonAnyType::Identifier(t) => {
                nullable(t.q_mark.is_some(), Ty::Named(t.type_.0.to_string()))
            }
            _ => Ty::Other,
        }
    }

    fn union(u: &MayBeNull<UnionType>) -> Ty {
        let held = u.type_.body.list.iter().map(|m| match m {
            UnionMemberType::Single(t) => non_any(&t.type_),
            UnionMemberType::Union(u) => union(u),
        });
        nullable(u.q_mark.is_some(), Ty::Holds(held.collect()))
    }

    fn ty(t: &Type) -> Ty {
        match t {
            Type::Single(SingleType::Any(_)) => Ty::Other,
            Type::Single(SingleType::NonAny(t)) => non_any(t),
            Type::Union(u) => union(u),
        }
    }

    fn constant(t: &ConstType) -> Ty {
        match t {
            ConstType::Integer(t) => Ty::Number(integer(&t.type_)),
            ConstType::FloatingPoint(t) => Ty::Number(float(&t.type_)),
            ConstType::Byte(_) => Ty::Number("byte"),
            ConstType::Octet(_) => Ty::Number("octet"),
            ConstType::Identifier(t) => Ty::Named(t.type_.0.to_string()),
            ConstType::Boolean(_) | ConstType::Bigint(_) => Ty::Other,
        }
    }

    /// What a write to a `readonly` attribute of the extended attributes
    /// `list` does.
    fn write_of(list: &Option<ExtendedAttributeList>) -> Readonly {
        let named = |name: &str| {
            list.iter().flat_map(|l| &l.body.list).any(|a| match a {
                ExtendedAttribute::Ident(a) => a.lhs_identifier.0 == name,
                ExtendedAttribute::NoArgs(a) => (a.0).0 == name,
                _ => false,
            })
        };
        if named("PutForwards") {
            Readonly::Forwards
        } else if named("Replaceable") {
            Readonly::Replaceable
        } else if named("LegacyUnforgeable") {
            Readonly::Unforgeable
        } else {
            Readonly::Plain
        }
    }

    /// How many of `args` a call has to pass.
    fn required(args: &ArgumentList) -> usize {
        let required = |a: &&Argument| matches!(a, Argument::Single(a) if a.optional.is_none());
        args.list.iter().filter(required).count()
    }

    struct Container<'s> {
        sites: &'s mut Vec<Site>,
        name: &'s str,
        in_namespace: bool,
    }

    impl Container<'_> {
        fn site(&mut self, slot: Slot, ty: Ty) {
            self.sites.push(Site {
                container: self.name.to_string(),
                in_namespace: self.in_namespace,
                slot,
                ty,
            });
        }

        fn arguments(&mut self, args: &ArgumentList, slot: impl Fn(usize, String) -> Slot) {
            for (i, arg) in args.list.iter().enumerate() {
                let (name, ty) = match arg {
                    Argument::Single(a) => (a.identifier.0, ty(&a.type_.type_)),
                    Argument::Variadic(a) => (a.identifier.0, Ty::List(Box::new(ty(&a.type_)))),
                };
                self.site(slot(i, name.to_string()), ty);
            }
        }

        fn operation(
            &mut self,
            name: Option<&str>,
            is_static: bool,
            ret: &Type,
            args: &ArgumentList,
        ) {
            // An unnamed getter, setter or deleter: its first argument is
            // the index or the name.
            let Some(operation) = name else {
                self.site(Slot::Unnamed(INDEX_VALUE), ty(ret));
                self.arguments(args, |i, _| match i {
                    0 => Slot::Unnamed(INDEX_KEY),
                    _ => Slot::Unnamed(INDEX_VALUE),
                });
                return;
            };
            let operation = operation.to_string();
            let slot = Slot::Return {
                operation: operation.clone(),
                is_static,
            };
            self.site(slot, ty(ret));
            self.arguments(args, |_, name| Slot::Argument {
                operation: operation.clone(),
                is_static,
                name,
            });
        }

        fn property(&mut self, name: &str, is_static: bool, write: Option<Readonly>, of: &Type) {
            let slot = Slot::Property {
                name: name.to_string(),
                is_static,
                write,
            };
            self.site(slot, ty(of));
        }

        fn interface(&mut self, members: &[InterfaceMember]) {
            for m in members {
                match m {
                    InterfaceMember::Const(c) => {
                        let name = c.identifier.0.to_string();
                        self.site(Slot::Constant { name }, constant(&c.const_type))
                    }
                    InterfaceMember::Attribute(a) => {
                        let is_static =
                            matches!(a.modifier, Some(StringifierOrInheritOrStatic::Static(_)));
                        let write = a.readonly.map(|_| write_of(&a.attributes));
                        self.property(a.identifier.0, is_static, write, &a.type_.type_);
                    }
                    InterfaceMember::Constructor(c) => {
                        self.arguments(&c.args.body, |_, name| Slot::ConstructorArgument { name })
                    }
                    InterfaceMember::Operation(o) => {
                        let is_static = matches!(o.modifier, Some(StringifierOrStatic::Static(_)));
                        let name = o.identifier.map(|i| i.0);
                        self.operation(name, is_static, &o.return_type, &o.args.body);
                    }
                    InterfaceMember::Iterable(IterableInterfaceMember::Single(i)) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.type_))
                    }
                    InterfaceMember::Iterable(IterableInterfaceMember::Double(i)) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.0.type_));
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.2.type_));
                    }
                    InterfaceMember::AsyncIterable(AsyncIterableInterfaceMember::Single(i)) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.type_))
                    }
                    InterfaceMember::AsyncIterable(AsyncIterableInterfaceMember::Double(i)) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.0.type_));
                        self.site(Slot::Unnamed(ITERATION), ty(&i.generics.body.2.type_));
                    }
                    InterfaceMember::Maplike(l) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&l.generics.body.0.type_));
                        self.site(Slot::Unnamed(ITERATION), ty(&l.generics.body.2.type_));
                    }
                    InterfaceMember::Setlike(l) => {
                        self.site(Slot::Unnamed(ITERATION), ty(&l.generics.body.type_))
                    }
                    InterfaceMember::Stringifier(_) => {}
                }
            }
        }

        fn mixin(&mut self, members: &[MixinMember]) {
            for m in members {
                match m {
                    MixinMember::Const(c) => {
                        let name = c.identifier.0.to_string();
                        self.site(Slot::Constant { name }, constant(&c.const_type))
                    }
                    MixinMember::Attribute(a) => {
                        let write = a.readonly.map(|_| write_of(&a.attributes));
                        self.property(a.identifier.0, false, write, &a.type_.type_)
                    }
                    MixinMember::Operation(o) => {
                        let name = o.identifier.map(|i| i.0);
                        self.operation(name, false, &o.return_type, &o.args.body);
                    }
                    MixinMember::Stringifier(_) => {}
                }
            }
        }

        fn namespace(&mut self, members: &[NamespaceMember]) {
            for m in members {
                match m {
                    NamespaceMember::Const(c) => {
                        let name = c.identifier.0.to_string();
                        self.site(Slot::Constant { name }, constant(&c.const_type))
                    }
                    NamespaceMember::Attribute(a) => {
                        let write = Some(write_of(&a.attributes));
                        self.property(a.identifier.0, false, write, &a.type_.type_)
                    }
                    NamespaceMember::Operation(o) => {
                        let name = o.identifier.map(|i| i.0);
                        self.operation(name, false, &o.return_type, &o.args.body);
                    }
                }
            }
        }

        fn dictionary(&mut self, members: &[DictionaryMember]) {
            for m in members {
                self.property(m.identifier.0, false, None, &m.type_.type_);
            }
        }
    }

    /// The namespace `[LegacyNamespace]` names, and the sites of each
    /// `[LegacyFactoryFunction]`, a constructor under its own name.
    fn attributes<'a>(list: &Option<ExtendedAttributeList<'a>>, idl: &mut Idl) -> Option<&'a str> {
        let mut namespace = None;
        for a in list.iter().flat_map(|l| &l.body.list) {
            match a {
                ExtendedAttribute::Ident(a) if a.lhs_identifier.0 == "LegacyNamespace" => {
                    if let IdentifierOrString::Identifier(name) = a.rhs {
                        namespace = Some(name.0);
                    }
                }
                ExtendedAttribute::NamedArgList(a)
                    if a.lhs_identifier.0 == "LegacyFactoryFunction" =>
                {
                    let name = a.rhs_identifier.0.to_string();
                    let fewest = idl.factories.entry(name).or_insert(usize::MAX);
                    *fewest = (*fewest).min(required(&a.args.body));
                    let mut factory = Container {
                        sites: &mut idl.sites,
                        name: a.rhs_identifier.0,
                        in_namespace: false,
                    };
                    factory.arguments(&a.args.body, |_, name| Slot::ConstructorArgument { name });
                }
                _ => {}
            }
        }
        namespace
    }

    fn constructs(members: &[InterfaceMember]) -> Option<usize> {
        let custom = |a: &ExtendedAttribute| matches!(a, ExtendedAttribute::NoArgs(a) if (a.0).0 == "HTMLConstructor");
        let constructors = members.iter().filter_map(|m| match m {
            InterfaceMember::Constructor(c) => {
                let custom = c.attributes.iter().flat_map(|l| &l.body.list).any(custom);
                (!custom).then(|| required(&c.args.body))
            }
            _ => None,
        });
        constructors.min()
    }

    let mut idl = Idl {
        sites: Vec::new(),
        typedefs: BTreeMap::new(),
        unparsed: Vec::new(),
        interfaces: BTreeMap::new(),
        factories: BTreeMap::new(),
        globals: BTreeSet::from(["Window".to_string()]),
        mixins: BTreeSet::new(),
    };
    // A partial states no `[LegacyNamespace]`: its interface's does.
    let mut namespaces: BTreeMap<String, String> = BTreeMap::new();
    for (file, src) in files {
        let mut rest = src.as_str();
        loop {
            let (after, definitions) =
                weedle::Definitions::parse(rest).unwrap_or((rest, Vec::new()));
            for d in &definitions {
                if let Definition::Interface(d) = d {
                    let name = d.identifier.0.to_string();
                    if let Some(namespace) = attributes(&d.attributes, &mut idl) {
                        namespaces.insert(name.clone(), namespace.to_string());
                    }
                    idl.interfaces.insert(name, constructs(&d.members.body));
                }
                let sites = &mut idl.sites;
                let container = |sites, name, in_namespace| Container {
                    sites,
                    name,
                    in_namespace,
                };
                match d {
                    Definition::Interface(d) => {
                        container(sites, d.identifier.0, false).interface(&d.members.body)
                    }
                    Definition::PartialInterface(d) => {
                        container(sites, d.identifier.0, false).interface(&d.members.body)
                    }
                    Definition::CallbackInterface(d) => {
                        container(sites, d.identifier.0, false).interface(&d.members.body)
                    }
                    Definition::InterfaceMixin(d) => {
                        idl.mixins.insert(d.identifier.0.to_string());
                        container(sites, d.identifier.0, false).mixin(&d.members.body)
                    }
                    Definition::PartialInterfaceMixin(d) => {
                        container(sites, d.identifier.0, false).mixin(&d.members.body)
                    }
                    Definition::Namespace(d) => {
                        container(sites, d.identifier.0, true).namespace(&d.members.body)
                    }
                    Definition::PartialNamespace(d) => {
                        container(sites, d.identifier.0, true).namespace(&d.members.body)
                    }
                    Definition::Dictionary(d) => {
                        container(sites, d.identifier.0, false).dictionary(&d.members.body)
                    }
                    Definition::PartialDictionary(d) => {
                        container(sites, d.identifier.0, false).dictionary(&d.members.body)
                    }
                    Definition::Callback(d) => {
                        let mut c = container(sites, d.identifier.0, false);
                        c.site(Slot::Unnamed(CALLBACK), ty(&d.return_type));
                        c.arguments(&d.arguments.body, |_, _| Slot::Unnamed(CALLBACK));
                    }
                    Definition::Typedef(d) => {
                        let name = d.identifier.0.to_string();
                        idl.typedefs.insert(name, ty(&d.type_.type_));
                    }
                    Definition::IncludesStatement(d) => {
                        if d.lhs_identifier.0 == "Window" {
                            idl.globals.insert(d.rhs_identifier.0.to_string());
                        }
                    }
                    Definition::Enum(_) | Definition::Implements(_) => {}
                }
            }
            let stuck = after.trim_start();
            if stuck.is_empty() {
                break;
            }
            let end = definition_end(stuck);
            let text = stuck[..end].to_string();
            // What the parse of an interface would have said of `new`, less
            // the arguments it requires.
            let (kind, name) = definition_head(&text);
            if kind == ["interface"] {
                let text = uncommented(&text);
                let custom = |at: usize| text[..at].trim_end().ends_with("[HTMLConstructor]");
                let mut constructors = text.match_indices("constructor(");
                let constructs = constructors.any(|(at, _)| !custom(at));
                idl.interfaces.insert(name, constructs.then_some(0));
            } else if kind == ["interface", "mixin"] {
                idl.mixins.insert(name);
            }
            idl.unparsed.push(Unparsed {
                file: file.clone(),
                text,
            });
            rest = &stuck[end..];
        }
    }
    let path = |name: &str| match namespaces.get(name) {
        Some(namespace) => format!("{namespace}.{name}"),
        None => name.to_string(),
    };
    for site in idl.sites.iter_mut().filter(|s| !s.in_namespace) {
        site.container = path(&site.container);
    }
    let interfaces = std::mem::take(&mut idl.interfaces);
    idl.interfaces = interfaces.into_iter().map(|(n, c)| (path(&n), c)).collect();
    idl
}

/// `text` without its `//` comments.
fn uncommented(text: &str) -> String {
    let lines = text.lines().map(|l| l.split("//").next().unwrap());
    lines.collect::<Vec<_>>().join("\n")
}

/// Where the definition `text` starts with ends: past the `;` that
/// closes it.
fn definition_end(text: &str) -> usize {
    let (mut depth, mut comment, mut string) = (0usize, false, false);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\n' => comment = false,
            _ if comment => {}
            '"' => string = !string,
            _ if string => {}
            '/' if chars.peek().is_some_and(|(_, next)| *next == '/') => comment = true,
            '{' | '(' | '[' | '<' => depth += 1,
            '}' | ')' | ']' | '>' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return i + 1,
            _ => {}
        }
    }
    text.len()
}

/// The keywords of a definition's kind and the name its text declares,
/// past its extended attributes.
fn definition_head(text: &str) -> (Vec<String>, String) {
    let text = uncommented(text);
    let mut rest = text.trim_start();
    if rest.starts_with('[') {
        let mut depth = 0usize;
        let closed = rest.char_indices().find(|(_, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        rest = &rest[closed.map_or(rest.len(), |(i, _)| i + 1)..];
    }
    let mut words = rest
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty());
    let kinds = [
        "partial",
        "callback",
        "interface",
        "mixin",
        "dictionary",
        "namespace",
    ];
    let mut kind = Vec::new();
    for word in &mut words {
        if !kinds.contains(&word) {
            return (kind, word.to_string());
        }
        kind.push(word.to_string());
    }
    (kind, String::new())
}

/// How often `text` names a type `narrow` holds, or a WebIDL type narrower
/// than `double`, outside a constant: the sites a definition that isn't
/// parsed would have had, near enough.
fn narrow_mentions(text: &str, narrow: impl Fn(&str) -> bool) -> usize {
    let mut n = 0;
    for statement in uncommented(text).split(';') {
        let words: Vec<&str> = statement
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        if words.contains(&"const") {
            continue;
        }
        let mut i = 0;
        while i < words.len() {
            if words[i] == "long" && words.get(i + 1) == Some(&"long") {
                i += 2;
                continue;
            }
            if matches!(words[i], "long" | "short" | "octet" | "byte" | "float") || narrow(words[i])
            {
                n += 1;
            }
            i += 1;
        }
    }
    n
}

/// The scalar of a WebIDL numeric type narrower than `double`. `long long`
/// is a JS number as `double` is, so it has none.
fn scalar(number: &str) -> Option<AbiScalar> {
    Some(match number {
        "byte" => AbiScalar::I8,
        "octet" => AbiScalar::U8,
        "short" => AbiScalar::I16,
        "unsigned short" => AbiScalar::U16,
        "long" => AbiScalar::I32,
        "unsigned long" => AbiScalar::U32,
        "float" | "unrestricted float" => AbiScalar::F32,
        _ => return None,
    })
}

/// The number a WebIDL type is, through what `@tw-abi` reaches.
enum Shape {
    /// A numeric type under nullable, list and promise types alone.
    Leaf(&'static str),
    /// A union or a record, with a number narrower than `double` in it or
    /// not.
    Held(bool),
    None,
}

fn shape(ty: &Ty, typedefs: &BTreeMap<String, Ty>, depth: usize) -> Shape {
    match ty {
        Ty::Number(n) => Shape::Leaf(n),
        Ty::Named(name) => match typedefs.get(name) {
            Some(ty) if depth < 16 => shape(ty, typedefs, depth + 1),
            _ => Shape::None,
        },
        Ty::Nullable(t) | Ty::List(t) | Ty::Promise(t) => shape(t, typedefs, depth),
        Ty::Holds(held) => {
            let narrow = held.iter().any(|t| match shape(t, typedefs, depth) {
                Shape::Leaf(n) => scalar(n).is_some(),
                Shape::Held(narrow) => narrow,
                Shape::None => false,
            });
            Shape::Held(narrow)
        }
        Ty::Other => Shape::None,
    }
}

/// A member of a class or an interface, as WebIDL names it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Constructor,
    /// A static property of one numeric literal, or one of a variable
    /// that is an object of them.
    Constant(String),
    StaticProperty(String),
    StaticMethod(String),
    Property(String),
    Method(String),
}

impl Key {
    fn is(&self, m: &Member) -> bool {
        match (self, m) {
            (Key::Constructor, Member::Constructor(_)) => true,
            (Key::Constant(n), Member::StaticGetter(g)) => {
                g.js_name == *n && matches!(g.type_ref, TypeRef::NumberLiteral(..))
            }
            (Key::StaticProperty(n), Member::StaticGetter(g)) => g.js_name == *n,
            (Key::StaticProperty(n), Member::StaticSetter(s)) => s.js_name == *n,
            (Key::StaticMethod(n), Member::StaticMethod(m)) => m.js_name == *n,
            (Key::Property(n), Member::Getter(g)) => g.js_name == *n,
            (Key::Property(n), Member::Setter(s)) => s.js_name == *n,
            (Key::Method(n), Member::Method(m)) => m.js_name == *n,
            _ => false,
        }
    }

    fn is_static(&self) -> bool {
        matches!(
            self,
            Key::Constructor | Key::Constant(_) | Key::StaticProperty(_) | Key::StaticMethod(_)
        )
    }
}

/// A type of `lib.dom.d.ts`, or the one of each overload: a member's of
/// the class or interface at `path`, or else that of the function or the
/// variable there, and its parameter's of the name if one is given.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    path: String,
    key: Option<Key>,
    parameter: Option<String>,
}

impl Target {
    fn describe(&self) -> String {
        let member = match &self.key {
            None => String::new(),
            Some(Key::Constructor) => ".constructor".to_string(),
            Some(
                Key::Constant(n)
                | Key::StaticProperty(n)
                | Key::StaticMethod(n)
                | Key::Property(n)
                | Key::Method(n),
            ) => format!(".{n}"),
        };
        let parameter = self.parameter.as_ref().map(|p| format!("({p})"));
        format!("{}{member}{}", self.path, parameter.unwrap_or_default())
    }

    /// What the target is, as the head of `dom.tw` counts it. `types` is
    /// how many it holds: a property's getter and setter are two.
    fn kind(&self, variable: bool, types: usize) -> &'static str {
        match (&self.key, &self.parameter) {
            (None, Some(_)) => "function parameter",
            (None, None) if variable => "variable",
            (None, None) => "function return",
            (Some(Key::Constructor), _) => "constructor parameter",
            (Some(Key::Constant(_)), _) => "constant",
            (Some(Key::StaticMethod(_)), Some(_)) => "static method parameter",
            (Some(Key::StaticMethod(_)), None) => "static method return",
            (Some(Key::Method(_)), Some(_)) => "method parameter",
            (Some(Key::Method(_)), None) => "method return",
            (Some(Key::StaticProperty(_) | Key::Property(_)), _) if types == 1 => {
                "readonly property"
            }
            (Some(Key::StaticProperty(_) | Key::Property(_)), _) => "property",
        }
    }
}

fn js_name(p: &Param) -> &str {
    p.js_name.as_deref().unwrap_or(&p.name)
}

fn members(kind: &TypeKind) -> Option<&[Member]> {
    match kind {
        TypeKind::Class(c) => Some(&c.members),
        TypeKind::Interface(i) => Some(&i.members),
        TypeKind::DiscriminatedUnion(d) => Some(&d.members),
        _ => None,
    }
}

fn members_mut(kind: &mut TypeKind) -> Option<&mut Vec<Member>> {
    match kind {
        TypeKind::Class(c) => Some(&mut c.members),
        TypeKind::Interface(i) => Some(&mut i.members),
        TypeKind::DiscriminatedUnion(d) => Some(&mut d.members),
        _ => None,
    }
}

/// The types `key` and `parameter` name in a declaration: of each overload
/// that has the parameter, or of the getter and the setter.
fn types<'d>(
    kind: &'d mut TypeKind,
    key: Option<&Key>,
    parameter: Option<&str>,
) -> Vec<&'d mut TypeRef> {
    fn of<'p>(
        params: &'p mut [Param],
        own: Option<&'p mut TypeRef>,
        parameter: Option<&str>,
    ) -> Option<&'p mut TypeRef> {
        match parameter {
            Some(name) => {
                let named = params.iter_mut().find(|p| js_name(p) == name);
                named.map(|p| &mut p.type_ref)
            }
            None => own,
        }
    }
    let Some(key) = key else {
        return match kind {
            TypeKind::Function(f) => {
                let first = of(&mut f.params, Some(&mut f.return_type), parameter);
                let rest = f.overloads.iter_mut();
                let rest =
                    rest.filter_map(|o| of(&mut o.params, Some(&mut o.return_type), parameter));
                first.into_iter().chain(rest).collect()
            }
            TypeKind::Variable(v) if parameter.is_none() => vec![&mut v.type_ref],
            _ => Vec::new(),
        };
    };
    let kind = match (kind, key) {
        (TypeKind::Variable(v), Key::Constant(name)) => {
            let named = v.constants.iter_mut().filter(|g| g.js_name == *name);
            return named.map(|g| &mut g.type_ref).collect();
        }
        (kind, _) => kind,
    };
    let members = members_mut(kind).into_iter().flatten();
    members
        .filter(|m| key.is(m))
        .filter_map(|m| match m {
            Member::Getter(g) => of(&mut [], Some(&mut g.type_ref), parameter),
            Member::Setter(s) => of(&mut [], Some(&mut s.type_ref), parameter),
            Member::StaticGetter(g) => of(&mut [], Some(&mut g.type_ref), parameter),
            Member::StaticSetter(s) => of(&mut [], Some(&mut s.type_ref), parameter),
            Member::Method(m) => of(&mut m.params, Some(&mut m.return_type), parameter),
            Member::StaticMethod(m) => of(&mut m.params, Some(&mut m.return_type), parameter),
            Member::Constructor(c) => of(&mut c.params, None, parameter),
            Member::IndexSignature(_) => None,
        })
        .collect()
}

/// How a scalar reaches the number of a TypeScript type.
enum Reach {
    /// It is written `number`.
    Number,
    /// It is written as an alias that has the scalar.
    Alias(String, AbiScalar),
    /// It is written as an alias of `number` that has none.
    Unstated,
    No,
}

/// The declarations of `lib.dom.d.ts` as ts-gen parses it, by the path
/// that names each in JS.
struct Dom {
    names: BTreeMap<String, Vec<TypeId>>,
    /// What each alias is written as.
    aliases: HashMap<String, TypeRef>,
    /// The aliases given a scalar, as their typedef states it.
    widths: BTreeMap<String, AbiScalar>,
    /// The classes and interfaces that descend from each.
    descendants: HashMap<String, Vec<String>>,
}

impl Dom {
    fn index(module: &Module, gctx: &GlobalContext) -> Dom {
        fn walk(gctx: &GlobalContext, ids: &[TypeId], prefix: &str, dom: &mut Dom) {
            for &id in ids {
                let name = match &gctx.get_type(id).kind {
                    TypeKind::Namespace(n) => {
                        let prefix = format!("{prefix}{}.", n.name);
                        walk(gctx, &n.declarations, &prefix, dom);
                        continue;
                    }
                    TypeKind::Class(c) => &c.js_name,
                    TypeKind::Interface(i) => &i.js_name,
                    TypeKind::DiscriminatedUnion(d) => &d.js_name,
                    TypeKind::Function(f) => &f.js_name,
                    TypeKind::Variable(v) => &v.js_name,
                    TypeKind::TypeAlias(a) => {
                        dom.aliases
                            .insert(format!("{prefix}{}", a.name), a.target.clone());
                        &a.name
                    }
                    _ => continue,
                };
                let ids = dom.names.entry(format!("{prefix}{name}")).or_default();
                ids.push(id);
            }
        }
        let mut dom = Dom {
            names: BTreeMap::new(),
            aliases: HashMap::new(),
            widths: BTreeMap::new(),
            descendants: HashMap::new(),
        };
        let namespaces = module.types.iter().filter_map(|id| {
            let TypeKind::Namespace(n) = &gctx.get_type(*id).kind else {
                return None;
            };
            Some(&n.declarations)
        });
        let nested: HashSet<TypeId> = namespaces.flatten().copied().collect();
        let top = module.types.iter().filter(|id| !nested.contains(id));
        let top: Vec<TypeId> = top.copied().collect();
        walk(gctx, &top, "", &mut dom);
        let classes = dom.names.keys().filter(|p| dom.class(gctx, p).is_ok());
        let mut descendants: HashMap<String, Vec<String>> = HashMap::new();
        for path in classes {
            for ancestor in dom.ancestors(gctx, path) {
                descendants.entry(ancestor).or_default().push(path.clone());
            }
        }
        dom.descendants = descendants;
        dom
    }

    /// The one declaration at `path` that `is`.
    fn one(
        &self,
        gctx: &GlobalContext,
        path: &str,
        is: impl Fn(&TypeKind) -> bool,
    ) -> Result<TypeId, &'static str> {
        let ids = self.names.get(path).map(Vec::as_slice).unwrap_or_default();
        let mut ids = ids.iter().filter(|id| is(&gctx.get_type(**id).kind));
        match (ids.next(), ids.next()) {
            (Some(id), None) => Ok(*id),
            (None, _) => Err(UNDECLARED),
            (Some(_), Some(_)) => Err(AMBIGUOUS),
        }
    }

    /// The class or interface at `path`.
    fn class(&self, gctx: &GlobalContext, path: &str) -> Result<TypeId, &'static str> {
        self.one(gctx, path, |k| members(k).is_some())
    }

    /// The function or the variable at `path`.
    fn global(&self, gctx: &GlobalContext, path: &str, function: bool) -> Option<TypeId> {
        let is = |k: &TypeKind| match function {
            true => matches!(k, TypeKind::Function(_)),
            false => matches!(k, TypeKind::Variable(_)),
        };
        self.one(gctx, path, is).ok()
    }

    /// The classes and interfaces the one at `path` extends.
    fn parents(&self, gctx: &GlobalContext, path: &str) -> Vec<String> {
        let Ok(id) = self.class(gctx, path) else {
            return Vec::new();
        };
        let parents: Vec<&TypeRef> = match &gctx.get_type(id).kind {
            TypeKind::Class(c) => c.extends.iter().map(|h| &h.type_ref).collect(),
            TypeKind::Interface(i) => i.extends.iter().map(|h| &h.type_ref).collect(),
            _ => Vec::new(),
        };
        let namespace = path.rsplit_once('.').map(|(namespace, _)| namespace);
        let parents = parents.into_iter().filter_map(|p| match p {
            TypeRef::Reference { segments, .. } => {
                let name = segments.join(".");
                let beside = namespace.map(|n| format!("{n}.{name}"));
                let beside = beside.filter(|p| self.names.contains_key(p));
                Some(beside.unwrap_or(name))
            }
            _ => None,
        });
        parents.collect()
    }

    /// Every class and interface the one at `path` descends from.
    fn ancestors(&self, gctx: &GlobalContext, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = self.parents(gctx, path);
        while let Some(parent) = next.pop() {
            if !out.contains(&parent) {
                next.extend(self.parents(gctx, &parent));
                out.push(parent);
            }
        }
        out
    }

    /// The declaration that holds `key` for `container`: its own, or the
    /// one it extends that does, as TypeScript's `HTMLCollectionBase`
    /// holds `HTMLCollection`'s.
    fn locate(
        &self,
        gctx: &GlobalContext,
        container: &str,
        key: &Key,
        depth: usize,
    ) -> Result<String, &'static str> {
        let id = self.class(gctx, container)?;
        let members = members(&gctx.get_type(id).kind).unwrap_or_default();
        if members.iter().any(|m| key.is(m)) {
            return Ok(container.to_string());
        }
        let parents = self.parents(gctx, container).into_iter();
        parents
            .filter(|_| depth < 16 && !key.is_static())
            .find_map(|p| self.locate(gctx, &p, key, depth + 1).ok())
            .ok_or(NO_MEMBER)
    }

    /// The types of `lib.dom.d.ts` a WebIDL site is: its member's, and
    /// the global's that a member of `Window` or of a mixin of it is too.
    fn targets(
        &self,
        gctx: &GlobalContext,
        site: &Site,
        globals: &BTreeSet<String>,
    ) -> Result<Vec<Target>, &'static str> {
        let (key, parameter) = match &site.slot {
            Slot::Unnamed(why) => return Err(why),
            Slot::Constant { name } => return self.constants(gctx, site, name),
            Slot::Property {
                name, is_static, ..
            } => match is_static {
                true => (Key::StaticProperty(name.clone()), None),
                false => (Key::Property(name.clone()), None),
            },
            Slot::Return {
                operation,
                is_static,
            } => match is_static {
                true => (Key::StaticMethod(operation.clone()), None),
                false => (Key::Method(operation.clone()), None),
            },
            Slot::Argument {
                operation,
                is_static,
                name,
            } => match is_static {
                true => (Key::StaticMethod(operation.clone()), Some(name.clone())),
                false => (Key::Method(operation.clone()), Some(name.clone())),
            },
            Slot::ConstructorArgument { name } => (Key::Constructor, Some(name.clone())),
        };
        let global = |prefix: &str| {
            let (name, function) = match &key {
                Key::Property(name) => (name, false),
                Key::Method(name) => (name, true),
                _ => return None,
            };
            let path = format!("{prefix}{name}");
            self.global(gctx, &path, function)?;
            Some(Target {
                path,
                key: None,
                parameter: parameter.clone(),
            })
        };
        if site.in_namespace {
            let prefix = format!("{}.", site.container);
            let declared = self.names.keys().any(|path| path.starts_with(&prefix));
            let why = if declared { NO_MEMBER } else { UNDECLARED };
            return global(&prefix).map(|t| vec![t]).ok_or(why);
        }
        let member = self.locate(gctx, &site.container, &key, 0);
        let mut targets: Vec<Target> = member
            .iter()
            .map(|path| Target {
                path: path.clone(),
                key: Some(key.clone()),
                parameter: parameter.clone(),
            })
            .collect();
        if globals.contains(&site.container) {
            targets.extend(global(""));
        }
        match (targets.is_empty(), member) {
            (true, Err(why)) => Err(why),
            _ => Ok(targets),
        }
    }

    /// The constants of `lib.dom.d.ts` a WebIDL constant is: the static
    /// of its interface and of each that descends from it, as one that
    /// includes its mixin does, or the property of the object of
    /// constants a callback interface is.
    fn constants(
        &self,
        gctx: &GlobalContext,
        site: &Site,
        name: &str,
    ) -> Result<Vec<Target>, &'static str> {
        let key = Key::Constant(name.to_string());
        let container = &site.container;
        let target = |path: &String| Target {
            path: path.clone(),
            key: Some(key.clone()),
            parameter: None,
        };
        let descendants = self.descendants.get(container).into_iter().flatten();
        let declares = |path: &&String| {
            let class = self.class(gctx, path).ok();
            let members = class.and_then(|id| members(&gctx.get_type(id).kind));
            members.is_some_and(|members| members.iter().any(|m| key.is(m)))
        };
        let classes = std::iter::once(container).chain(descendants);
        let mut targets: Vec<Target> = classes.filter(declares).map(target).collect();
        let object = self.one(
            gctx,
            container,
            |k| matches!(k, TypeKind::Variable(v) if v.constants.iter().any(|g| g.js_name == name)),
        );
        targets.extend(object.is_ok().then(|| target(container)));
        match (targets.is_empty(), self.names.contains_key(container)) {
            (false, _) => Ok(targets),
            (true, true) => Err(NO_MEMBER),
            (true, false) => Err(UNDECLARED),
        }
    }

    /// As `TypeRef::with_abi_scalar` reads a type, down to its leaf.
    fn reach(&self, ty: &TypeRef, depth: usize) -> Reach {
        if let Some((core, _)) = ty.split_empties() {
            return self.reach(&core, depth);
        }
        if let TypeRef::Array(inner) = ty {
            return self.reach(inner, depth);
        }
        if let Some([inner]) = ty.as_generic_head("Promise") {
            return self.reach(inner, depth);
        }
        let Some(name) = ty.as_ident() else {
            return match ty {
                TypeRef::Number => Reach::Number,
                _ => Reach::No,
            };
        };
        if let Some(scalar) = self.widths.get(name) {
            return Reach::Alias(name.to_string(), *scalar);
        }
        match self.aliases.get(name) {
            Some(target) if depth < 16 => match self.reach(target, depth + 1) {
                Reach::Number | Reach::Unstated => Reach::Unstated,
                reach => reach,
            },
            _ => Reach::No,
        }
    }
}

/// `counts` as `label n, label n`, the most frequent first.
fn tally(counts: &BTreeMap<&str, usize>) -> String {
    let mut counts: Vec<(&str, usize)> = counts.iter().map(|(k, n)| (*k, *n)).collect();
    counts.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), *k));
    let counts = counts.iter().map(|(k, n)| format!("{k} {n}"));
    counts.collect::<Vec<_>>().join(", ")
}

/// What a WebIDL site of a width narrower than `double` comes to. A site
/// that is several types of `lib.dom.d.ts` comes to the first of these
/// that any does.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Set,
    /// The alias TypeScript writes has the width.
    Alias(String),
    Skip(&'static str),
}

/// Gives each number of `lib.dom.d.ts` the width its WebIDL site states:
/// an alias as its typedef does, what TypeScript writes `number`, and a
/// constant, the literal of its value.
/// `notes` is what was given one, and what wasn't by why.
fn widths(idl: &Idl, dom: &mut Dom, gctx: &mut GlobalContext, notes: &mut Vec<String>) {
    let mut typedefs: BTreeMap<&str, usize> = BTreeMap::new();
    let narrow_typedef = |name: &str| match shape(idl.typedefs.get(name)?, &idl.typedefs, 0) {
        Shape::Leaf(n) => scalar(n),
        _ => None,
    };
    for name in idl.typedefs.keys() {
        let Some(scalar) = narrow_typedef(name) else {
            continue;
        };
        let alias = dom.one(gctx, name, |k| matches!(k, TypeKind::TypeAlias(_)));
        let why = match alias {
            Ok(id) => {
                let TypeKind::TypeAlias(alias) = &mut gctx.get_type_mut(id).kind else {
                    unreachable!()
                };
                let number = matches!(dom.reach(&alias.target, 0), Reach::Number);
                match alias.target.with_abi_scalar(scalar).filter(|_| number) {
                    Some(target) => {
                        alias.target = target;
                        dom.widths.insert(name.clone(), scalar);
                        continue;
                    }
                    None => "the TypeScript alias is not `number`, `number | null` or `number[]`",
                }
            }
            Err(_) => "TypeScript declares no alias of the name",
        };
        *typedefs.entry(why).or_default() += 1;
    }

    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    // Each WebIDL site of a TypeScript type, as the scalar it states: a
    // `double` or a `long long` states none.
    let mut claims: BTreeMap<Target, Vec<(usize, Option<AbiScalar>)>> = BTreeMap::new();
    let mut outcomes: Vec<Option<Outcome>> = vec![None; idl.sites.len()];
    for (i, site) in idl.sites.iter().enumerate() {
        let scalar = match shape(&site.ty, &idl.typedefs, 0) {
            Shape::Leaf(n) => scalar(n),
            Shape::Held(true) => {
                outcomes[i] = Some(Outcome::Skip(HELD));
                continue;
            }
            _ => continue,
        };
        match dom.targets(gctx, site, &idl.globals) {
            Ok(targets) => {
                for target in targets {
                    claims.entry(target).or_default().push((i, scalar));
                }
            }
            Err(why) if scalar.is_some() => outcomes[i] = Some(Outcome::Skip(why)),
            Err(_) => {}
        }
    }

    let mut settle = |site: usize, outcome: Outcome| {
        let settled = &mut outcomes[site];
        if settled.as_ref().is_none_or(|s| outcome < *s) {
            *settled = Some(outcome);
        }
    };
    let (mut by_scalar, mut by_kind) = (BTreeMap::new(), BTreeMap::new());
    let mut constants: BTreeMap<&str, usize> = BTreeMap::new();
    let mut disagreements = Vec::new();
    for (target, claims) in &claims {
        let narrow = claims.iter().filter(|c| c.1.is_some()).map(|c| c.0);
        let constant = matches!(target.key, Some(Key::Constant(_)));
        let variable = |k: &TypeKind| matches!(k, TypeKind::Variable(_));
        let id = match &target.key {
            Some(_) => (dom.class(gctx, &target.path).ok()).or_else(|| {
                dom.one(gctx, &target.path, variable)
                    .ok()
                    .filter(|_| constant)
            }),
            None => dom.names[&target.path].iter().copied().find(|id| {
                let kind = &gctx.get_type(*id).kind;
                matches!(kind, TypeKind::Function(_) | TypeKind::Variable(_))
            }),
        };
        let kind = &mut gctx.get_type_mut(id.expect("a target is declared")).kind;
        let variable = matches!(kind, TypeKind::Variable(_));
        let types = types(kind, target.key.as_ref(), target.parameter.as_deref());
        let count = types.len();
        let scalar = match claims.iter().all(|c| c.1 == claims[0].1) {
            true => claims[0].1,
            false => {
                narrow.for_each(|site| settle(site, Outcome::Skip(CONFLICT)));
                continue;
            }
        };
        let Some(scalar) = scalar else {
            // An alias narrows a site WebIDL gives no such width.
            for ty in types {
                if let Reach::Alias(name, s) = dom.reach(ty, 0) {
                    disagreements.push(format!(
                        "`{}` is no narrower than `double` and written `{name}`, `{}`",
                        target.describe(),
                        s.as_str()
                    ));
                }
            }
            continue;
        };
        let mut outcome = Outcome::Skip(NO_PARAMETER);
        for ty in types {
            // A constant is the literal of its value.
            let reach = match (constant, &*ty) {
                (true, TypeRef::NumberLiteral(..)) => Reach::Number,
                _ => dom.reach(ty, 0),
            };
            let next = match reach {
                Reach::Number => match ty.with_abi_scalar(scalar) {
                    Some(narrowed) => {
                        *ty = narrowed;
                        Outcome::Set
                    }
                    None if constant => Outcome::Skip(UNHELD),
                    None => Outcome::Skip(UNREACHED),
                },
                Reach::Alias(name, s) if s == scalar => Outcome::Alias(name),
                Reach::Alias(..) => {
                    disagreements.push(format!(
                        "`{}` is `{}` and written as an alias of another width",
                        target.describe(),
                        scalar.as_str()
                    ));
                    Outcome::Skip(DISAGREES)
                }
                Reach::Unstated => Outcome::Skip(UNSTATED),
                Reach::No => Outcome::Skip(UNREACHED),
            };
            // No parameter of the name is only the reason of no overload.
            if next < outcome || outcome == Outcome::Skip(NO_PARAMETER) {
                outcome = next;
            }
        }
        if outcome == Outcome::Set && constant {
            *constants.entry(scalar.as_str()).or_default() += 1;
        } else if outcome == Outcome::Set {
            *by_scalar.entry(scalar.as_str()).or_default() += 1;
            *by_kind.entry(target.kind(variable, count)).or_default() += 1;
        }
        narrow.for_each(|site| settle(site, outcome.clone()));
    }

    let (mut set, mut set_constants) = (0, 0);
    let mut covered: BTreeMap<String, usize> = BTreeMap::new();
    for (site, outcome) in idl.sites.iter().zip(outcomes) {
        match outcome.unwrap_or(Outcome::Skip("")) {
            Outcome::Skip("") => {}
            Outcome::Set if matches!(site.slot, Slot::Constant { .. }) => set_constants += 1,
            Outcome::Set => set += 1,
            Outcome::Alias(name) => *covered.entry(name).or_default() += 1,
            Outcome::Skip(why) => *skipped.entry(why).or_default() += 1,
        }
    }
    let narrow = |name: &str| narrow_typedef(name).is_some();
    let lost: usize = idl
        .unparsed
        .iter()
        .map(|u| narrow_mentions(&u.text, narrow))
        .sum();
    let mut unparsed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for u in &idl.unparsed {
        let names = unparsed.entry(&u.file).or_default();
        let (_, name) = definition_head(&u.text);
        if !names.contains(&name) {
            names.push(name);
        }
    }

    let mut aliases: BTreeMap<&str, usize> = BTreeMap::new();
    for scalar in dom.widths.values() {
        *aliases.entry(scalar.as_str()).or_default() += 1;
    }
    notes.push(format!(
        "Widths, from the WebIDL of dom/webref-{WEBREF}/. A `long long` is a JS number, as a \
         `double` is, and has none."
    ));
    notes.push(format!(
        "{:>6}  aliases ({}), which {} sites of the WebIDL are written as",
        dom.widths.len(),
        tally(&aliases),
        covered.values().sum::<usize>(),
    ));
    notes.push(format!(
        "{:>6}  types TypeScript writes `number` ({}), for {set} sites of the WebIDL:",
        by_scalar.values().sum::<usize>(),
        tally(&by_scalar),
    ));
    notes.push(format!("        {}", tally(&by_kind)));
    notes.push(format!(
        "{:>6}  constants ({}), for {set_constants} sites of the WebIDL",
        constants.values().sum::<usize>(),
        tally(&constants),
    ));
    notes.push("Sites of the WebIDL narrower than `double` with no width, by why:".into());
    let mut skipped: Vec<(&str, usize)> = skipped.into_iter().collect();
    skipped.sort_by_key(|(why, n)| (std::cmp::Reverse(*n), *why));
    for (why, n) in &skipped {
        notes.push(format!("{n:>6}  {why}"));
    }
    if !disagreements.is_empty() {
        notes.push("Sites an alias gives a width the WebIDL doesn't:".into());
        notes.extend(disagreements.iter().map(|d| format!("  {d}")));
    }
    notes.push("Typedefs of such a width with none:".into());
    for (why, n) in &typedefs {
        notes.push(format!("{n:>6}  {why}"));
    }
    if !unparsed.is_empty() {
        notes.push(format!(
            "Definitions weedle {WEEDLE} doesn't parse, which name such a width {lost} times:"
        ));
        for (file, names) in &unparsed {
            notes.push(format!("  {file}: {}", names.join(", ")));
        }
    }
}

/// Drops the `new` of each interface the WebIDL gives no constructor: it
/// throws whatever it is given, so nothing binds it. A signature that
/// passes fewer arguments than any constructor the WebIDL gives requires
/// throws as surely: it requires them where it has them to pass, and is
/// dropped where it hasn't. One the WebIDL doesn't declare keeps what
/// TypeScript declares.
fn constructors(idl: &Idl, dom: &Dom, gctx: &mut GlobalContext, notes: &mut Vec<String>) {
    /// Whether `new` can pass the `fewest` arguments a constructor
    /// requires, each of which it requires then. `short` counts the
    /// signatures that can't, and those that now require them.
    fn passes(c: &mut ConstructorMember, fewest: usize, short: &mut (usize, usize)) -> bool {
        let required = |p: &&Param| !p.optional && !p.variadic;
        let rest = c.params.iter().take(fewest).any(|p| p.variadic);
        if rest || c.params.iter().take_while(required).count() >= fewest {
            return true;
        }
        if c.params.len() < fewest {
            short.0 += 1;
            return false;
        }
        short.1 += 1;
        c.params[..fewest]
            .iter_mut()
            .for_each(|p| p.optional = false);
        true
    }
    let (mut kept, mut dropped, mut unknown, mut short) = (0, 0, 0, (0, 0));
    for (path, ids) in &dom.names {
        for &id in ids {
            let kind = &mut gctx.get_type_mut(id).kind;
            let declared = match &*kind {
                TypeKind::Interface(i) if !i.construct.is_empty() => true,
                kind => {
                    let members = members(kind).unwrap_or_default();
                    members.iter().any(|m| matches!(m, Member::Constructor(_)))
                }
            };
            if !declared {
                continue;
            }
            let constructs = match idl.factories.get(path) {
                Some(fewest) => Some(Some(*fewest)),
                None => idl.interfaces.get(path).copied(),
            };
            let fewest = match constructs {
                Some(fewest) => fewest,
                None => {
                    unknown += 1;
                    continue;
                }
            };
            match fewest {
                Some(_) => kept += 1,
                None => dropped += 1,
            }
            let mut passes =
                |c: &mut ConstructorMember| fewest.is_some_and(|n| passes(c, n, &mut short));
            if let TypeKind::Interface(i) = kind {
                i.construct.retain_mut(&mut passes);
            }
            let members = members_mut(kind).expect("it has a constructor");
            members.retain_mut(|m| match m {
                Member::Constructor(c) => passes(c),
                _ => true,
            });
        }
    }
    notes.push("Interfaces TypeScript declares a `new` of:".into());
    notes.push(format!(
        "{dropped:>6}  the WebIDL gives no constructor, or `[HTMLConstructor]`'s: not bound"
    ));
    let (unbound, required) = short;
    notes.push(format!(
        "{kept:>6}  the WebIDL gives one, which {} signatures pass fewer arguments than it \
         requires, of which {unbound} are not bound and {required} now require them",
        unbound + required
    ));
    notes.push(format!("{unknown:>6}  the WebIDL doesn't declare"));
}

/// Drops the setter of what the WebIDL declares `readonly` and TypeScript
/// doesn't: a global, which is an attribute of `Window` or of a mixin it
/// includes and a `var` to TypeScript, stated a `const`, a namespace's
/// attribute, as one is, and an interface's. A write to a
/// `[Replaceable]` one redefines the property as whatever is written,
/// which is no write of its type, so it is none either. `[PutForwards]`
/// writes to an attribute of the value read: an interface's keeps the
/// setter TypeScript types as that one, and a global's, which has the one
/// type of its variable, has none.
fn readonly(idl: &Idl, dom: &Dom, gctx: &mut GlobalContext, notes: &mut Vec<String>) {
    let mut globals: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut namespaced, mut properties, mut forwarded) = (0, 0, 0);
    for site in &idl.sites {
        let Slot::Property {
            name,
            is_static,
            write: Some(write),
        } = &site.slot
        else {
            continue;
        };
        let global = match site.in_namespace {
            true => Some(format!("{}.{name}", site.container)),
            false => (!is_static && idl.globals.contains(&site.container)).then(|| name.clone()),
        };
        let variable = global.and_then(|path| dom.global(gctx, &path, false));
        if let Some(TypeKind::Variable(v)) = variable.map(|id| &mut gctx.get_type_mut(id).kind) {
            if !v.is_const {
                v.is_const = true;
                match site.in_namespace {
                    true => namespaced += 1,
                    false => *globals.entry(write.describe()).or_default() += 1,
                }
            }
        }
        let class = dom.class(gctx, &site.container).ok();
        let members = class.and_then(|id| members_mut(&mut gctx.get_type_mut(id).kind));
        let Some(members) = members.filter(|_| !site.in_namespace) else {
            continue;
        };
        let written = |m: &Member| match m {
            Member::Setter(s) => !is_static && s.js_name == *name,
            Member::StaticSetter(s) => *is_static && s.js_name == *name,
            _ => false,
        };
        if *write == Readonly::Forwards {
            forwarded += members.iter().filter(|m| written(m)).count();
            continue;
        }
        let before = members.len();
        members.retain(|m| !written(m));
        properties += before - members.len();
    }
    notes.push("Setters TypeScript declares of what the WebIDL declares `readonly`:".into());
    notes.push(format!(
        "{:>6}  of a global, an attribute of `Window` or of a mixin it includes ({}): not bound",
        globals.values().sum::<usize>(),
        tally(&globals),
    ));
    notes.push(format!(
        "{namespaced:>6}  of a namespace's attribute: not bound"
    ));
    notes.push(format!(
        "{properties:>6}  of an interface's attribute: not bound"
    ));
    notes.push(format!(
        "{forwarded:>6}  of an interface's `[PutForwards]` attribute, typed as what it writes to"
    ));
}

/// States each WebIDL constant TypeScript declares on instances alone as
/// the static every other is: a mixin's, and that of an interface with no
/// interface object. A class that includes the mixin has the constant its
/// own static declares, and no getter of the mixin's beside it. An
/// interface with a static is no dictionary, as the parse classifies one.
fn instance_constants(idl: &Idl, dom: &Dom, gctx: &mut GlobalContext, notes: &mut Vec<String>) {
    let mut stated = 0;
    for site in &idl.sites {
        let Slot::Constant { name } = &site.slot else {
            continue;
        };
        let Ok(id) = dom.class(gctx, &site.container) else {
            continue;
        };
        let kind = &mut gctx.get_type_mut(id).kind;
        let before = stated;
        let members = members_mut(kind).expect("it is a class or an interface");
        let other = members.iter().any(|m| match m {
            Member::StaticGetter(g) => g.js_name == *name,
            Member::StaticSetter(s) => s.js_name == *name,
            Member::Setter(s) => s.js_name == *name,
            _ => false,
        });
        for m in members.iter_mut().filter(|_| !other) {
            let Member::Getter(g) = m else {
                continue;
            };
            let literal = matches!(g.type_ref, TypeRef::NumberLiteral(..));
            if g.js_name != *name || !literal || g.optional || g.throws != Throws::None {
                continue;
            }
            *m = Member::StaticGetter(StaticGetterMember {
                scope: g.scope,
                js_name: g.js_name.clone(),
                type_ref: g.type_ref.clone(),
                optional: false,
                doc: g.doc.take(),
                throws: Throws::None,
            });
            stated += 1;
        }
        if let TypeKind::Interface(i) = kind {
            if stated > before {
                i.classification = classify_interface(&i.members);
            }
        }
    }
    let heading = "Constants TypeScript declares on instances alone, each stated a static:";
    notes.push(heading.into());
    notes.push(format!(
        "{stated:>6}  of a mixin, or of an interface with no interface object"
    ));
}

/// States what the WebIDL declares an `interface` or an `interface mixin`
/// no dictionary, where TypeScript declares properties alone and no `var`
/// of it: nothing builds an instance of one from its properties, so it has
/// no object factory. A WebIDL `dictionary` keeps its own.
fn interfaces(idl: &Idl, dom: &Dom, gctx: &mut GlobalContext, notes: &mut Vec<String>) {
    let (mut own, mut mixins) = (0, 0);
    let declared = idl.interfaces.keys().map(|name| (name, false));
    for (name, mixin) in declared.chain(idl.mixins.iter().map(|name| (name, true))) {
        let Ok(id) = dom.class(gctx, name) else {
            continue;
        };
        let TypeKind::Interface(i) = &mut gctx.get_type_mut(id).kind else {
            continue;
        };
        if i.classification != InterfaceClassification::Dictionary {
            continue;
        }
        i.classification = InterfaceClassification::ClassLike;
        match mixin {
            true => mixins += 1,
            false => own += 1,
        }
    }
    let heading = "Interfaces TypeScript declares as properties alone, each stated no dictionary:";
    notes.push(heading.into());
    notes.push(format!(
        "{own:>6}  the WebIDL declares an `interface`, and {mixins} an `interface mixin`: no object factory"
    ));
}

/// What a path of `dom/throws.txt` lists of a class or an interface: a
/// member's JS name, whether it is static, and whether the path is of a
/// write, `Interface.property=`.
type Listed<'a> = (&'a str, bool, bool);

/// The properties whose read throws, and whose write, each by its path.
#[derive(Default)]
struct Accessors {
    getters: BTreeSet<String>,
    setters: BTreeSet<String>,
    /// Those an ancestor of a class or an interface is listed with, by
    /// the path each has there, a write's ending in `=`. The parse
    /// declares none of them: the IR does, where a class has the members
    /// of an interface it implements.
    inherited: BTreeSet<String>,
}

/// The paths `dom/throws.txt` lists, in the order it lists them.
fn listed(text: &str) -> Result<Vec<&str>, String> {
    let mut paths: Vec<&str> = Vec::new();
    let mut last = None;
    for line in text.lines() {
        let path = line.split('#').next().unwrap().trim();
        if path.is_empty() {
            last = None;
            continue;
        }
        if last.is_some_and(|last| last >= path) {
            return Err(format!("`{path}` is out of order"));
        }
        if paths.contains(&path) {
            return Err(format!("`{path}` is listed twice"));
        }
        last = Some(path);
        paths.push(path);
    }
    Ok(paths)
}

/// A timer's handle is a number in a browser and an object in Node, so
/// what `setTimeout` returns and `clearTimeout` takes is `any`, whatever
/// width WebIDL states: the parameter of each, or its result.
const HANDLES: &[(&str, Option<&str>)] = &[
    ("setTimeout", None),
    ("setInterval", None),
    ("clearTimeout", Some("id")),
    ("clearInterval", Some("id")),
];

fn handles(dom: &Dom, gctx: &mut GlobalContext) {
    fn set(params: &mut [Param], result: &mut TypeRef, param: Option<&str>) -> usize {
        match param {
            None => *result = TypeRef::Any,
            Some(name) => match params.iter_mut().find(|p| js_name(p) == name) {
                Some(p) => {
                    p.type_ref = TypeRef::Any;
                    // `any` takes `undefined`, which was what let it be left out.
                    p.optional = true;
                }
                None => return 0,
            },
        }
        1
    }
    for &(name, param) in HANDLES {
        let mut found = 0;
        let function = dom.global(gctx, name, true).unwrap();
        if let TypeKind::Function(f) = &mut gctx.get_type_mut(function).kind {
            found += set(&mut f.params, &mut f.return_type, param);
            for o in &mut f.overloads {
                found += set(&mut o.params, &mut o.return_type, param);
            }
        }
        let scope = dom.class(gctx, "WindowOrWorkerGlobalScope").unwrap();
        let mut methods = 0;
        for m in members_mut(&mut gctx.get_type_mut(scope).kind)
            .into_iter()
            .flatten()
        {
            match m {
                Member::Method(m) if m.js_name == name => {
                    methods += set(&mut m.params, &mut m.return_type, param);
                }
                _ => {}
            }
        }
        assert!(found > 0 && methods > 0, "`{name}` has no handle");
    }
}

/// States what throws, which `list` alone says: a method, a function or
/// a constructor it doesn't name never does, and a method it names throws
/// wherever a descendant of its class or interface declares it again. One
/// that returns a promise is left as it is: it fails by rejecting it.
///
/// A getter and a setter have no untyped throw to state in the parse, so
/// the ones the list names are returned, each by its path, for the IR.
fn throws(
    list: &[&str],
    dom: &Dom,
    gctx: &mut GlobalContext,
    notes: &mut Vec<String>,
) -> Result<Accessors, String> {
    // What a path's last name is of a member, and whether the path is a
    // write: `(name, is_static, write)`.
    fn named(m: &Member) -> Option<Listed<'_>> {
        match m {
            Member::Constructor(_) => Some(("constructor", true, false)),
            Member::Method(m) => Some((&m.js_name, false, false)),
            Member::StaticMethod(m) => Some((&m.js_name, true, false)),
            Member::Getter(g) => Some((&g.js_name, false, false)),
            Member::StaticGetter(g) => Some((&g.js_name, true, false)),
            Member::Setter(s) => Some((&s.js_name, false, true)),
            Member::StaticSetter(s) => Some((&s.js_name, true, true)),
            Member::IndexSignature(_) => None,
        }
    }
    let paths: HashSet<&str> = list.iter().copied().collect();
    // The members each class or interface is listed with, and with those
    // its ancestors are: an instance member is its descendants' too.
    let mut own: HashMap<&str, HashSet<Listed<'_>>> = HashMap::new();
    let mut errors = Vec::new();
    for path in list {
        let (read, write) = match path.strip_suffix('=') {
            Some(read) => (read, true),
            None => (*path, false),
        };
        let global = |value| dom.global(gctx, read, value).is_some();
        if !write && (global(true) || global(false)) {
            continue;
        }
        let member = read.rsplit_once('.').and_then(|(container, name)| {
            let id = dom.class(gctx, container).ok()?;
            let kind = &gctx.get_type(id).kind;
            let construct = matches!(kind, TypeKind::Interface(i) if !i.construct.is_empty());
            let construct = construct.then_some(("constructor", true, false));
            let named = members(kind).unwrap_or_default().iter().filter_map(named);
            let named = named
                .chain(construct)
                .filter(|m| m.0 == name && m.2 == write);
            let named: Vec<Listed<'_>> = named.map(|m| (name, m.1, write)).collect();
            (!named.is_empty()).then_some((container, named))
        });
        match (member, write) {
            (Some((container, named)), _) => own.entry(container).or_default().extend(named),
            (None, false) => errors.push(format!("`{path}` names nothing of lib.dom.d.ts")),
            (None, true) => errors.push(format!(
                "`{path}` names no writable property of lib.dom.d.ts"
            )),
        }
    }
    let mut lists: HashMap<&str, HashSet<Listed<'_>>> = HashMap::new();
    for path in dom.names.keys().filter(|p| dom.class(gctx, p).is_ok()) {
        let listed = own.get(path.as_str()).cloned().unwrap_or_default();
        let mut all = listed.clone();
        for ancestor in dom.ancestors(gctx, path) {
            let inherited = own.get(ancestor.as_str()).into_iter().flatten();
            for member in inherited.filter(|m| !m.1) {
                if listed.contains(member) {
                    let name = match member.2 {
                        true => format!("{}=", member.0),
                        false => member.0.to_string(),
                    };
                    errors.push(format!("`{path}.{name}` is what `{ancestor}.{name}` lists"));
                }
                all.insert(*member);
            }
        }
        lists.insert(path, all);
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }

    let (mut thrown, mut never, mut promises) = (0, 0, 0);
    let (mut constructed, mut plain) = (0, 0);
    // The listed paths a signature of which throws, and returns a promise.
    let (mut sync, mut promised) = (HashSet::new(), HashSet::new());
    let mut callable = |key: String, ret: &TypeRef, throws: &mut Throws, listed: bool| {
        if ret.as_generic_head("Promise").is_some() {
            promises += 1;
            if listed {
                promised.insert(key);
            }
        } else if listed {
            thrown += 1;
            sync.insert(key);
        } else if *throws == Throws::None {
            *throws = Throws::Never;
            never += 1;
        }
    };
    let mut constructor = |throws: &mut Throws, listed: bool| match listed {
        true => constructed += 1,
        false => {
            *throws = Throws::Never;
            plain += 1;
        }
    };
    let mut accessors = Accessors::default();
    for (path, listed) in &lists {
        let own = own.get(path);
        let inherited = listed
            .iter()
            .filter(|m| !own.is_some_and(|o| o.contains(m)));
        accessors.inherited.extend(inherited.map(|m| match m.2 {
            true => format!("{path}.{}=", m.0),
            false => format!("{path}.{}", m.0),
        }));
    }
    let Accessors {
        getters, setters, ..
    } = &mut accessors;
    for (path, ids) in &dom.names {
        let listed = lists.get(path.as_str());
        let listed = |name: &str, is_static, write| {
            listed.is_some_and(|l| l.contains(&(name, is_static, write)))
        };
        let member = |name: &str, is_static| listed(name, is_static, false);
        let own = member("constructor", true);
        for &id in ids {
            match &mut gctx.get_type_mut(id).kind {
                TypeKind::Function(f) => {
                    let listed = paths.contains(path.as_str());
                    callable(path.clone(), &f.return_type, &mut f.throws, listed);
                    for o in &mut f.overloads {
                        callable(path.clone(), &o.return_type, &mut o.throws, listed);
                    }
                }
                TypeKind::Variable(_) => {
                    if paths.contains(path.as_str()) {
                        getters.insert(path.clone());
                    }
                }
                kind => {
                    if let TypeKind::Interface(i) = kind {
                        for c in &mut i.construct {
                            constructor(&mut c.throws, own);
                        }
                    }
                    for m in members_mut(kind).into_iter().flatten() {
                        match m {
                            Member::Method(m) => {
                                let listed = member(&m.js_name, false);
                                let key = format!("{path}.{}", m.js_name);
                                callable(key, &m.return_type, &mut m.throws, listed)
                            }
                            Member::StaticMethod(m) => {
                                let listed = member(&m.js_name, true);
                                let key = format!("{path}.{}", m.js_name);
                                callable(key, &m.return_type, &mut m.throws, listed)
                            }
                            Member::Constructor(c) => constructor(&mut c.throws, own),
                            Member::Getter(g) if member(&g.js_name, false) => {
                                getters.insert(format!("{path}.{}", g.js_name));
                            }
                            Member::StaticGetter(g) if member(&g.js_name, true) => {
                                getters.insert(format!("{path}.{}", g.js_name));
                            }
                            Member::Setter(s) if listed(&s.js_name, false, true) => {
                                setters.insert(format!("{path}.{}", s.js_name));
                            }
                            Member::StaticSetter(s) if listed(&s.js_name, true, true) => {
                                setters.insert(format!("{path}.{}", s.js_name));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    // A member keyed by a symbol, which no path names, is held apart.
    for m in gctx.scopes.symbol_members_mut() {
        if let Member::Method(m) = m {
            callable(String::new(), &m.return_type, &mut m.throws, false);
        }
    }
    // A promise fails by rejecting, so a path of promises alone says nothing.
    let idle = |p: &&&str| promised.contains(**p) && !sync.contains(**p);
    let idle: Vec<String> = (list.iter().filter(idle))
        .map(|p| format!("`{p}` returns a promise, which rejects: it throws nothing"))
        .collect();
    if !idle.is_empty() {
        return Err(idle.join("\n"));
    }
    notes.push(format!(
        "What throws, which the {} paths of dom/throws.txt alone say, by signature:",
        list.len()
    ));
    notes.push(format!(
        "{thrown:>6}  of a method or a function throw, {never} never do, and {promises} \
         return a promise"
    ));
    notes.push(format!(
        "{constructed:>6}  of a constructor throw, and {plain} never do"
    ));
    Ok(accessors)
}

/// `throws` on each getter and each setter of `accessors`, a path in JS,
/// and what's wrong if the IR has none at one. One a class is given of
/// an interface it implements throws as that one does: how many of those
/// there are is returned, the getters and the setters.
fn throwing_accessors(
    ir: &mut ts_gen_abi::ir::Ir,
    accessors: &Accessors,
) -> Result<(usize, usize), String> {
    use ts_gen_abi::ir::{Decl, JsEntry, Member, MemberKind, Path};
    struct Found {
        stated: Accessors,
        given: (usize, usize),
    }
    fn accessor(m: &mut Member, prefix: &str, listed: &Accessors, found: &mut Found) {
        let js = &m.meta.attrs.js;
        let (name, write) = match &m.kind {
            MemberKind::Get(name) => (name, false),
            MemberKind::Set(name) => (name, true),
            MemberKind::Method(name) if js.contains(&JsEntry::Getter) => (name, false),
            MemberKind::Method(name) if js.contains(&JsEntry::Setter) => (name, true),
            _ => return,
        };
        let renamed = js.iter().find_map(|e| match e {
            JsEntry::Name(name) => Some(name),
            _ => None,
        });
        let path = format!("{prefix}{}", renamed.unwrap_or(name));
        let (own, stated, given, suffix) = match write {
            false => (
                &listed.getters,
                &mut found.stated.getters,
                &mut found.given.0,
                "",
            ),
            true => (
                &listed.setters,
                &mut found.stated.setters,
                &mut found.given.1,
                "=",
            ),
        };
        if own.contains(&path) {
            m.throws = Some(Path::err());
            stated.insert(path);
        } else if !m.is_static && listed.inherited.contains(&format!("{path}{suffix}")) {
            m.throws = Some(Path::err());
            *given += 1;
        }
    }
    fn walk(items: &mut [Decl], prefix: &str, listed: &Accessors, found: &mut Found) {
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    walk(&mut n.items, &format!("{prefix}{}.", n.name), listed, found)
                }
                Decl::Class(c) => {
                    let prefix = format!("{prefix}{}.", c.name);
                    for m in &mut c.members {
                        accessor(m, &prefix, listed, found);
                    }
                }
                Decl::Member(m) => accessor(m, prefix, listed, found),
                Decl::Enum(_) | Decl::Module(_) | Decl::Alias(_) => {}
            }
        }
    }
    let mut found = Found {
        stated: Accessors::default(),
        given: (0, 0),
    };
    walk(&mut ir.items, "", accessors, &mut found);
    // Each as the list writes it: a write ends in `=`.
    let missing = |(kind, write): (&str, &str), listed: &BTreeSet<String>, found| {
        let missing = listed.difference(found).map(|p| format!("`{p}{write}`"));
        let missing: Vec<String> = missing.collect();
        (!missing.is_empty()).then(|| format!("the IR has no {kind} {}", missing.join(", ")))
    };
    let getters = missing(("getter", ""), &accessors.getters, &found.stated.getters);
    let setters = missing(("setter", "="), &accessors.setters, &found.stated.setters);
    let missing: Vec<String> = getters.into_iter().chain(setters).collect();
    match missing.is_empty() {
        true => Ok(found.given),
        false => Err(missing.join("\n")),
    }
}

/// A line of `dom/views.txt`: a parameter of a method, and whether the
/// callee writes into it.
#[derive(Debug, PartialEq)]
struct View<'a> {
    line: &'a str,
    owner: &'a str,
    method: &'a str,
    /// The parameters of the one call a `method(a, b)` names.
    call: Option<Vec<&'a str>>,
    parameter: &'a str,
    mutable: bool,
    /// The `{@slice}` hint the line states, with the elements it lists.
    hint: SliceModeHint,
}

impl<'a> View<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (path, mode) = line.split_once(' ')?;
        let hint = SliceModeHint::parse(mode)?;
        let SliceModeHint::View { mutable, .. } = hint else {
            return None;
        };
        let (path, parameter) = path.rsplit_once('.')?;
        let (path, call) = match path.strip_suffix(')') {
            Some(path) => {
                let (path, call) = path.split_once('(')?;
                (path, Some(call.split(',').map(str::trim).collect()))
            }
            None => (path, None),
        };
        let (owner, method) = path.rsplit_once('.')?;
        Some(View {
            line,
            owner,
            method,
            call,
            parameter,
            mutable,
            hint,
        })
    }
}

/// States `{@slice view}` or `{@slice mut view}` on each parameter `list`
/// names, in every overload of its method that has it, or in the one call
/// a line names. Nothing else of `dom.tw` is a view: the lowering never
/// infers one.
fn views<'a>(
    list: &[&'a str],
    dom: &Dom,
    gctx: &mut GlobalContext,
) -> Result<Vec<View<'a>>, String> {
    fn method(m: &mut Member) -> Option<(&str, &mut Vec<Param>)> {
        match m {
            Member::Method(m) => Some((&m.js_name, &mut m.params)),
            Member::StaticMethod(m) => Some((&m.js_name, &mut m.params)),
            _ => None,
        }
    }
    let mut views = Vec::new();
    let mut errors = Vec::new();
    for &line in list {
        let Some(view) = View::parse(line) else {
            errors.push(format!(
                "`{line}` is no `Interface.method.parameter view` or `mut view`"
            ));
            continue;
        };
        let (mut methods, mut stated) = (0, 0);
        let owner = dom.class(gctx, view.owner).ok();
        let kind = owner.map(|id| &mut gctx.get_type_mut(id).kind);
        let mut none = Vec::new();
        let members = kind.and_then(members_mut).unwrap_or(&mut none);
        // The call a line names is a signature of its own: what passes
        // more is an overload beside it, which has no view.
        for i in (0..members.len()).rev() {
            let Some(call) = &view.call else { break };
            let Some((name, params)) = method(&mut members[i]) else {
                continue;
            };
            let passed = params.iter().map(js_name).take(call.len());
            let longer = name == view.method
                && params.len() > call.len()
                && passed.eq(call.iter().copied())
                && params[call.len()..].iter().all(|p| p.optional);
            if longer {
                let mut longer = members[i].clone();
                method(&mut longer).unwrap().1[call.len()].optional = false;
                method(&mut members[i]).unwrap().1.truncate(call.len());
                members.insert(i + 1, longer);
            }
        }
        for m in members.iter_mut() {
            let Some((name, params)) = method(m) else {
                continue;
            };
            if name != view.method {
                continue;
            }
            methods += 1;
            let call = view.call.as_ref();
            if call.is_some_and(|c| !params.iter().map(js_name).eq(c.iter().copied())) {
                continue;
            }
            for p in params.iter_mut().filter(|p| js_name(p) == view.parameter) {
                p.slice_mode = Some(view.hint);
                stated += 1;
            }
        }
        match (methods, stated, &view.call) {
            (0, ..) => errors.push(format!("`{line}` names no method of lib.dom.d.ts")),
            (_, 0, Some(_)) => errors.push(format!("`{line}` names no call of the method")),
            (_, 0, None) => errors.push(format!("`{line}` names no parameter of the method")),
            _ => views.push(view),
        }
    }
    match errors.is_empty() {
        true => Ok(views),
        false => Err(errors.join("\n")),
    }
}

/// The overload a `mut view` of `views` is where its parameter is typed by
/// a type parameter whose bound is a buffer's view, which the lowering
/// gives no view: the bytes the callee fills, `@js(unshared)`, beside the
/// generic member. It returns nothing, as the member returns its argument
/// and a view is no handle.
fn views_of_type_parameters(ir: &mut ts_gen_abi::ir::Ir, views: &[View]) {
    use ts_gen_abi::ir::{Bound, Decl, Member, MemberKind, Scalar, Type};
    fn bytes(m: &Member, view: &View) -> Option<Member> {
        let named = matches!(&m.kind, MemberKind::Method(n) if n == view.method);
        let i = m.params.iter().position(|p| p.name == view.parameter)?;
        let of_view = m.tparams.iter().any(|t| {
            let bound = Some(Bound::Subtype(Type::named(["ArrayBufferView"])));
            Type::named([t.name.as_str()]) == m.params[i].ty && t.bound == bound
        });
        if !named || !view.mutable || view.call.is_some() || !of_view {
            return None;
        }
        let mut bytes = m.clone();
        bytes.tparams.clear();
        bytes.params[i].ty = Type::View {
            mutable: true,
            elem: Box::new(Type::Scalar(Scalar::U8)),
        };
        bytes.params[i].unshared = true;
        bytes.result = Type::Unit;
        Some(bytes)
    }
    fn walk(items: &mut [Decl], prefix: &str, views: &[View]) {
        for d in items {
            match d {
                Decl::Namespace(n) => walk(&mut n.items, &format!("{prefix}{}.", n.name), views),
                Decl::Class(c) => {
                    let owner = format!("{prefix}{}", c.name);
                    for view in views.iter().filter(|v| v.owner == owner) {
                        for i in (0..c.members.len()).rev() {
                            if let Some(bytes) = bytes(&c.members[i], view) {
                                c.members.insert(i + 1, bytes);
                            }
                        }
                    }
                }
                Decl::Member(_) | Decl::Enum(_) | Decl::Module(_) | Decl::Alias(_) => {}
            }
        }
    }
    walk(&mut ir.items, "", views);
}

/// How many overloads of the IR take a view `views` states, those the
/// callee reads and those it writes into, and what's wrong where a line
/// has none: its parameter is no typed array, no buffer and no
/// `ArrayBufferView`, or is lent no view of an element the line states.
fn lent(ir: &ts_gen_abi::ir::Ir, views: &[View]) -> Result<(usize, usize), String> {
    use ts_gen_abi::ir::{Decl, MemberKind, Scalar, Type};
    fn lends(t: &Type, write: bool) -> Option<&Type> {
        match t {
            Type::Nullable(t, _) => lends(t, write),
            Type::View { mutable, elem } => (*mutable == write).then_some(&**elem),
            _ => None,
        }
    }
    fn walk(items: &[Decl], prefix: &str, views: &[View], found: &mut [Vec<Type>]) {
        for d in items {
            match d {
                Decl::Namespace(n) => walk(&n.items, &format!("{prefix}{}.", n.name), views, found),
                Decl::Class(c) => {
                    let owner = format!("{prefix}{}", c.name);
                    for (view, found) in views.iter().zip(found.iter_mut()) {
                        if view.owner != owner {
                            continue;
                        }
                        let named = c.members.iter().filter(
                            |m| matches!(&m.kind, MemberKind::Method(n) if n == view.method),
                        );
                        let params = named.flat_map(|m| &m.params);
                        let params = params.filter(|p| p.name == view.parameter);
                        found.extend(params.filter_map(|p| lends(&p.ty, view.mutable).cloned()));
                    }
                }
                Decl::Member(_) | Decl::Enum(_) | Decl::Module(_) | Decl::Alias(_) => {}
            }
        }
    }
    let mut found = vec![Vec::new(); views.len()];
    walk(&ir.items, "", views, &mut found);
    let mut errors = Vec::new();
    for (v, found) in views.iter().zip(&found) {
        let SliceModeHint::View { elements, .. } = v.hint else {
            continue;
        };
        if found.is_empty() {
            errors.push(format!(
                "`{}`: `{}` is no typed array, no buffer and no `ArrayBufferView` in any \
                 overload, so it takes no view",
                v.line, v.parameter
            ));
            continue;
        }
        // The elements a line states are those of a buffer's views: a
        // typed array has its own.
        let stated = elements.scalars().into_iter().map(|s| s.scalar());
        let stated = stated.filter(|_| elements != Default::default());
        let unlent = |s: &Scalar| !found.contains(&Type::Scalar(*s));
        errors.extend(stated.filter(unlent).map(|s| {
            format!(
                "`{}`: `{}` is lent no view of `{}`: a line states the elements of a buffer \
                 or an `ArrayBufferView`",
                v.line,
                v.parameter,
                s.name()
            )
        }));
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let count = |mutable| {
        let of = views
            .iter()
            .zip(&found)
            .filter(|(v, _)| v.mutable == mutable);
        of.map(|(_, n)| n.len()).sum()
    };
    Ok((count(false), count(true)))
}

#[test]
fn an_accessor_the_ir_lacks_is_named_as_it_is_listed() {
    let mut ir = ts_gen_abi::text::parse("ir 1;\nclass URL { get href(): str; }").unwrap();
    let mut accessors = Accessors::default();
    accessors.getters.insert("URL.host".into());
    accessors.setters.insert("URL.href".into());
    assert_eq!(
        throwing_accessors(&mut ir, &accessors).unwrap_err(),
        "the IR has no getter `URL.host`\nthe IR has no setter `URL.href=`"
    );
}

#[test]
fn an_accessor_a_class_has_of_an_interface_throws_as_the_interfaces_does() {
    let ir = "ir 1;\ninterface Mixin { get a(): str; set a(value: str); get b(): str; }\n\
              class C implements Mixin { get a(): str; set a(value: str); get b(): str; }";
    let mut ir = ts_gen_abi::text::parse(ir).unwrap();
    let mut accessors = Accessors::default();
    accessors.setters.insert("Mixin.a".into());
    accessors.getters.insert("Mixin.b".into());
    accessors
        .inherited
        .extend(["C.a=", "C.b"].map(String::from));
    assert_eq!(throwing_accessors(&mut ir, &accessors), Ok((1, 1)));
    let text = ts_gen_abi::text::print(&ir);
    let stated = "get a(): str;\n  set a(value: str) throws;\n  get b(): str throws;";
    assert_eq!(text.matches(stated).count(), 2, "{text}");
}

#[test]
fn a_view_is_stated_where_its_line_names_a_typed_array() {
    let src = "interface Sink {
          fill(into: Uint8Array<ArrayBuffer>, at?: number): void;
          send(data: Float32Array): void;
          keep(data: ArrayBufferView): void;
          load(data: ArrayBuffer | ArrayBufferView | null, usage: number): void;
          pull(into: ArrayBufferView | null, at?: number): void;
          random<T extends ArrayBufferView>(array: T): T;
          pick<T extends Sink>(array: T): T;
          decode(input?: ArrayBuffer | ArrayBufferView, options?: Options): string;
        }
        interface Options { stream?: boolean }
        interface Body { read(into: Uint8Array): void; }
        interface Stream extends Body {}
        declare var Stream: { prototype: Stream; new(): Stream };";
    let (module, mut gctx) = ts_gen::parse_source(src, None).unwrap();
    let dom = Dom::index(&module, &gctx);
    for (line, error) in [
        (
            "Sink.fill.into",
            "is no `Interface.method.parameter view` or `mut view`",
        ),
        (
            "Sink.fill.into copy",
            "is no `Interface.method.parameter view` or `mut view`",
        ),
        ("Sink.drain.into view", "names no method of lib.dom.d.ts"),
        ("Source.fill.into view", "names no method of lib.dom.d.ts"),
        ("Sink.fill.from view", "names no parameter of the method"),
        ("Sink.fill(at).into view", "names no call of the method"),
        ("Sink.fill(into).at view", "names no call of the method"),
        // An element is a typed array's, stated once.
        (
            "Sink.keep.data view u8 str",
            "is no `Interface.method.parameter view` or `mut view`",
        ),
        (
            "Sink.keep.data view f32 f32",
            "is no `Interface.method.parameter view` or `mut view`",
        ),
    ] {
        let stated = views(&[line], &dom, &mut gctx);
        assert_eq!(stated.unwrap_err(), format!("`{line}` {error}"));
    }
    let lines = [
        "Body.read.into mut view",
        "Sink.decode(input).input view",
        "Sink.fill.into mut view",
        "Sink.keep.data view",
        "Sink.load.data view u8 f32",
        "Sink.pull.into mut view u16",
        "Sink.random.array mut view",
        "Sink.send.data view",
    ];
    let stated = views(&lines, &dom, &mut gctx).unwrap();
    // A type parameter of another bound is none of them.
    let none = views(&["Sink.pick.array mut view"], &dom, &mut gctx).unwrap();
    let mut ir = ts_gen::lower::lower(&module, &gctx).ir;
    views_of_type_parameters(&mut ir, &stated);
    views_of_type_parameters(&mut ir, &none);
    assert_eq!(lent(&ir, &stated), Ok((5, 6)));
    // A typed array is lent as its own elements, whatever a line states.
    let own = views(&["Sink.send.data view u16"], &dom, &mut gctx).unwrap();
    assert_eq!(
        lent(&ir, &own).unwrap_err(),
        "`Sink.send.data view u16`: `data` is lent no view of `u16`: a line states the elements \
         of a buffer or an `ArrayBufferView`"
    );
    assert_eq!(
        lent(&ir, &none).unwrap_err(),
        "`Sink.pick.array mut view`: `array` is no typed array, no buffer and no \
         `ArrayBufferView` in any overload, so it takes no view"
    );
    let text = ts_gen_abi::text::print(&ir);
    let members = [
        "fill(into: Uint8Array) throws;",
        "fill(@js(unshared) into: *mut u8[]) throws;",
        "fill(@js(unshared) into: *mut u8[], at: f64) throws;",
        "send(data: Float32Array) throws;",
        "send(data: *f32[]) throws;",
        // An `ArrayBufferView` and a buffer are lent as their bytes, and
        // one that can be `null` as bytes that can't.
        "keep(data: ArrayBufferView) throws;",
        "keep(data: *u8[]) throws;",
        "load(data: buffer!, usage: f64) throws;",
        "load(data: *u8[], usage: f64) throws;",
        // A view of each element its line states, in place of the bytes.
        "load(data: *f32[], usage: f64) throws;",
        "pull(into: ArrayBufferView!) throws;",
        "pull(into: *mut u16[]) throws;",
        "pull(into: ArrayBufferView!, at: f64) throws;",
        "pull(into: *mut u16[], at: f64) throws;",
        // The bytes of a type parameter's view are one more overload, which
        // gives nothing back.
        "random<T: ArrayBufferView>(array: T): T throws;",
        "random(@js(unshared) array: *mut u8[]) throws;",
        "pick<T: Sink>(array: T): T throws;",
        // The call a line names has the view, and no longer one.
        "decode(): str throws;",
        "decode(input: buffer): str throws;",
        "decode(input: *u8[]): str throws;",
        "decode(input: buffer?, options: Options): str throws;",
    ];
    for member in members {
        assert!(text.contains(member), "no `{member}` in:\n{text}");
    }
    for (name, overloads) in [("random", 2), ("pick", 1), ("decode", 4)] {
        let count = text.matches(&format!("  {name}")).count();
        assert_eq!(count, overloads, "{name} in:\n{text}");
    }
    // A class has the view of an interface it implements.
    assert_eq!(text.matches("read(into: *mut u8[])").count(), 2, "{text}");
}

#[test]
fn a_constant_has_the_width_its_webidl_states() {
    let idl = "typedef unsigned long GLenum;
        interface Node {
          const unsigned short ELEMENT_NODE = 1;
          const long long BIG = 2;
          const octet WIDE = 256;
        };
        interface mixin Base { const GLenum DEPTH = 0x100; };
        interface Context {};
        Context includes Base;
        [LegacyNoInterfaceObject] interface Extension { const GLenum MIN = 0x8007; };
        callback interface NodeFilter { const unsigned short FILTER_ACCEPT = 1; };";
    let idl = parse_idl(&[("dom.idl".into(), idl.into())]);
    let src = "interface Node { readonly ELEMENT_NODE: 1; readonly BIG: 2; readonly WIDE: 256; }
        declare var Node: {
          prototype: Node;
          readonly ELEMENT_NODE: 1;
          readonly BIG: 2;
          readonly WIDE: 256;
        };
        interface Base { readonly DEPTH: 0x100; draw(): void; }
        interface Context extends Base {}
        declare var Context: { prototype: Context; readonly DEPTH: 0x100 };
        interface Extension { readonly MIN: 0x8007; }
        type NodeFilter = (node: Node) => number;
        declare var NodeFilter: { readonly FILTER_ACCEPT: 1 };";
    let (module, mut gctx) = ts_gen::parse_source(src, None).unwrap();
    let mut dom = Dom::index(&module, &gctx);
    let mut notes = Vec::new();
    instance_constants(&idl, &dom, &mut gctx, &mut notes);
    widths(&idl, &mut dom, &mut gctx, &mut notes);
    let ir = ts_gen_abi::text::print(&ts_gen::lower::lower(&module, &gctx).ir);
    for (constant, count) in [
        ("static const ELEMENT_NODE: u16 = 1;", 1),
        // A `long long` is a JS number, and 256 is no `octet`.
        ("static const BIG: f64 = 2;", 1),
        ("static const WIDE: f64 = 256;", 1),
        // A mixin's, on it and on the class that includes it.
        ("static const DEPTH: u32 = 256;", 2),
        // One of an interface with no interface object.
        ("static const MIN: u32 = 32775;", 1),
        ("const FILTER_ACCEPT: u16 = 1;", 1),
    ] {
        assert_eq!(
            ir.matches(constant).count(),
            count,
            "`{constant}` in:\n{ir}"
        );
    }
    // No instance reads a constant, no enum is the type of one, and no
    // object of them is built.
    for getter in ["get DEPTH", "get MIN", "get ELEMENT_NODE", "enum ", "new"] {
        assert!(!ir.contains(getter), "`{getter}` in:\n{ir}");
    }
    let notes = notes.join("\n");
    for note in [
        "     2  of a mixin, or of an interface with no interface object",
        "     5  constants (u32 3, u16 2), for 4 sites of the WebIDL",
        "     1  a constant whose value its width doesn't hold",
    ] {
        assert!(notes.contains(note), "no `{note}` in:\n{notes}");
    }
}

#[test]
fn a_setter_of_what_the_webidl_declares_readonly_is_not_bound() {
    let idl = "interface Window {
          [LegacyUnforgeable] readonly attribute Document document;
          [Replaceable] readonly attribute Window self;
          [PutForwards=href, LegacyUnforgeable] readonly attribute Location location;
          attribute DOMString status;
        };
        interface mixin Scope { readonly attribute Crypto crypto; };
        Window includes Scope;
        namespace CSS { readonly attribute Registry highlights; };
        interface Document { [PutForwards=href] readonly attribute Location? location; };
        interface Pair {
          readonly attribute DOMString local;
          attribute DOMString remote;
          static readonly attribute long count;
        };";
    let idl = parse_idl(&[("dom.idl".into(), idl.into())]);
    let src = "interface Document {
          get location(): Location;
          set location(href: string);
          close(): void;
        }
        interface Location { assign(url: string): void; }
        interface Window { readonly self: Window; status: string; close(): void; }
        interface Crypto { randomUUID(): string; }
        interface Registry { clear(): void; }
        interface Console { log(): void; }
        declare var document: Document;
        declare var self: Window;
        declare var location: Location;
        declare var status: string;
        declare var crypto: Crypto;
        declare var console: Console;
        declare namespace CSS { var highlights: Registry; }
        interface Pair { local: string; remote: string; close(): void; }
        declare var Pair: { prototype: Pair; count: number; };";
    let (module, mut gctx) = ts_gen::parse_source(src, None).unwrap();
    let dom = Dom::index(&module, &gctx);
    let mut notes = Vec::new();
    readonly(&idl, &dom, &mut gctx, &mut notes);
    let ir = ts_gen_abi::text::print(&ts_gen::lower::lower(&module, &gctx).ir);
    let mut setters: Vec<&str> = ir.lines().map(str::trim).collect();
    setters.retain(|l| l.starts_with("set"));
    assert_eq!(
        setters,
        [
            // TypeScript types it as the `href` a write is forwarded to.
            "setLocation(value: str);",
            "set status(value: str);",
            "set status(value: str);",
            // What the WebIDL has no attribute of is as TypeScript declares it.
            "set console(value: Console);",
            "set remote(value: str);",
        ],
        "{ir}"
    );
    for getter in ["document", "self", "location", "crypto", "highlights"] {
        let getter = format!("get {getter}(): ");
        assert!(ir.contains(&getter), "no `{getter}` in:\n{ir}");
    }
    assert_eq!(
        notes,
        [
            "Setters TypeScript declares of what the WebIDL declares `readonly`:",
            "     4  of a global, an attribute of `Window` or of a mixin it includes \
             (`[LegacyUnforgeable]` 1, `[PutForwards]` 1, `[Replaceable]` 1, no extended \
             attribute 1): not bound",
            "     1  of a namespace's attribute: not bound",
            "     2  of an interface's attribute: not bound",
            "     1  of an interface's `[PutForwards]` attribute, typed as what it writes to",
        ]
    );
}

#[test]
fn an_interface_of_the_webidl_has_no_object_factory() {
    let idl = "interface Rate { readonly attribute double? alpha; };
        interface mixin Aria { attribute DOMString? role; };
        interface Held { attribute DOMString name; undefined close(); };
        dictionary Init { double alpha; };";
    let idl = parse_idl(&[("dom.idl".into(), idl.into())]);
    let src = "interface Rate { readonly alpha: number | null; }
        interface Aria { role: string | null; }
        interface Held { name: string; close(): void; }
        interface Init { alpha?: number; }
        interface Shape { width: number; }";
    let (module, mut gctx) = ts_gen::parse_source(src, None).unwrap();
    let dom = Dom::index(&module, &gctx);
    let factories = |gctx: &GlobalContext| {
        let ir = ts_gen_abi::text::print(&ts_gen::lower::lower(&module, gctx).ir);
        let mut of = Vec::new();
        let mut interface = "";
        for line in ir.lines() {
            match line.strip_prefix("interface ") {
                Some(rest) => interface = rest.split(' ').next().unwrap(),
                None if line.trim_start().starts_with("@js(object") => {
                    of.push(interface.to_string())
                }
                None => {}
            }
        }
        of
    };
    assert_eq!(factories(&gctx), ["Rate", "Aria", "Init", "Shape"]);
    let mut notes = Vec::new();
    interfaces(&idl, &dom, &mut gctx, &mut notes);
    // A dictionary of the WebIDL, and what it doesn't declare, keep theirs.
    assert_eq!(factories(&gctx), ["Init", "Shape"]);
    assert_eq!(
        notes,
        [
            "Interfaces TypeScript declares as properties alone, each stated no dictionary:",
            "     1  the WebIDL declares an `interface`, and 1 an `interface mixin`: no object factory",
        ]
    );
}

#[test]
fn a_new_of_fewer_arguments_than_its_webidl_requires_is_not_bound() {
    let idl = "interface Entry { constructor(EntryInit init); };
        interface Timeline { constructor(Options options, optional long more); };
        interface Either { constructor(DOMString a, DOMString b); constructor(); };
        interface Rest { constructor(DOMString first, DOMString... rest); };
        interface Frame { constructor(Frame from, long at); };
        [LegacyFactoryFunction=Sound(DOMString src)] interface Audio {
          [HTMLConstructor] constructor();
        };";
    let idl = parse_idl(&[("dom.idl".into(), idl.into())]);
    let src = "interface Options { close(): void }
        interface Entry { readonly time: number; }
        declare var Entry: { prototype: Entry; new(): Entry; };
        interface Timeline { readonly time: number; }
        declare var Timeline: { prototype: Timeline; new(options?: Options, more?: number): Timeline; };
        interface Either { readonly time: number; }
        declare var Either: { prototype: Either; new(): Either; new(a?: string, b?: string): Either; };
        interface Rest { readonly time: number; }
        declare var Rest: { prototype: Rest; new(...parts: string[]): Rest; };
        declare class Frame { constructor(from?: Frame); constructor(from: Frame, at: number); }
        interface Audio { readonly time: number; }
        declare var Audio: { prototype: Audio; new(): Audio; };
        interface Sound { readonly time: number; }
        declare var Sound: { prototype: Sound; new(): Sound; new(src: string): Sound; };";
    let (module, mut gctx) = ts_gen::parse_source(src, None).unwrap();
    let dom = Dom::index(&module, &gctx);
    let mut notes = Vec::new();
    constructors(&idl, &dom, &mut gctx, &mut notes);
    let ir = ts_gen_abi::text::print(&ts_gen::lower::lower(&module, &gctx).ir);
    let mut news: Vec<&str> = ir.lines().map(str::trim).collect();
    news.retain(|l| l.starts_with("new"));
    assert_eq!(
        news,
        [
            // What was optional and the WebIDL requires is required.
            "new(options: Options) throws;",
            "new(options: Options, more: f64) throws;",
            // One constructor of the WebIDL takes nothing.
            "new() throws;",
            "new(a: str) throws;",
            "new(a: str?, b: str) throws;",
            // A rest parameter passes as many as are required.
            "new(...parts: arr<str>) throws;",
            "new(from: Frame, at: f64) throws;",
            "new(src: str) throws;",
        ],
        "{ir}"
    );
    let notes = notes.join("\n");
    for note in [
        "     1  the WebIDL gives no constructor, or `[HTMLConstructor]`'s: not bound",
        "     6  the WebIDL gives one, which 4 signatures pass fewer arguments than it requires, \
         of which 3 are not bound and 1 now require them",
        "     0  the WebIDL doesn't declare",
    ] {
        assert!(notes.contains(note), "no `{note}` in:\n{notes}");
    }
}

#[test]
fn dom_ir_is_current() {
    let idl = read_idl(&root().join(format!("dom/webref-{WEBREF}")));
    let mut parsed = common::parse(&root().join("dom/dom.d.ts"), false).unwrap();
    let mut dom = Dom::index(&parsed.module, &parsed.gctx);
    let mut notes = vec!["What tests/dom.rs states on lib.dom.d.ts before it is lowered.".into()];
    constructors(&idl, &dom, &mut parsed.gctx, &mut notes);
    readonly(&idl, &dom, &mut parsed.gctx, &mut notes);
    handles(&dom, &mut parsed.gctx);
    instance_constants(&idl, &dom, &mut parsed.gctx, &mut notes);
    interfaces(&idl, &dom, &mut parsed.gctx, &mut notes);
    widths(&idl, &mut dom, &mut parsed.gctx, &mut notes);
    let list = std::fs::read_to_string(root().join("dom/throws.txt")).unwrap();
    let list = listed(&list).unwrap_or_else(|e| panic!("dom/throws.txt: {e}"));
    let accessors = throws(&list, &dom, &mut parsed.gctx, &mut notes)
        .unwrap_or_else(|e| panic!("dom/throws.txt: {e}"));
    let lines = std::fs::read_to_string(root().join("dom/views.txt")).unwrap();
    let lines = listed(&lines).unwrap_or_else(|e| panic!("dom/views.txt: {e}"));
    let views =
        views(&lines, &dom, &mut parsed.gctx).unwrap_or_else(|e| panic!("dom/views.txt: {e}"));
    let (mut given, mut overloads) = ((0, 0), (0, 0));
    let text = parsed
        .lower(true, |ir| {
            given = throwing_accessors(ir, &accessors)?;
            views_of_type_parameters(ir, &views);
            overloads = lent(ir, &views).map_err(|e| format!("dom/views.txt: {e}"))?;
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{}", e.lines().take(12).collect::<Vec<_>>().join("\n")));
    let copies = |n: usize| format!("and {n} that a class has of an interface it implements");
    let (getters, setters) = (accessors.getters.len(), accessors.setters.len());
    notes.push(format!("{getters:>6}  getters throw, {}", copies(given.0)));
    notes.push(format!("{setters:>6}  setters throw, {}", copies(given.1)));
    notes.push(format!(
        "What a callee is lent as a view of the caller's memory, which the {} lines of \
         dom/views.txt alone say, by overload:",
        views.len()
    ));
    let (read, written) = overloads;
    notes.push(format!("{read:>6}  are read, and {written} written into"));
    // The notes follow the generator's line, as its diagnostics do.
    let (generator, ir) = text.split_once('\n').unwrap();
    let notes: String = notes.iter().map(|n| format!("// {n}\n")).collect();
    let text = format!("{generator}\n{notes}{ir}");
    let path = root().join("dom/dom.tw");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current != text {
        let diff = similar::TextDiff::from_lines(&current, &text);
        let diff = diff.unified_diff().context_radius(2).to_string();
        let head: Vec<&str> = diff.lines().take(80).collect();
        panic!(
            "dom/dom.tw differs (BLESS=1 cargo test --test dom to update)\n{}",
            head.join("\n")
        );
    }
}
