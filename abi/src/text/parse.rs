use super::lex::{Tok, Token};
use super::{describe, Error};
use crate::ir::*;

type Res<T> = Result<T, Error>;

pub(super) struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    pub(super) fn new(toks: &'a [Token]) -> Self {
        Parser { toks, pos: 0 }
    }

    fn peek(&self) -> &'a Tok {
        &self.toks[self.pos].tok
    }

    fn peek_at(&self, n: usize) -> &'a Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    fn here(&self) -> Span {
        self.toks[self.pos].span
    }

    fn err_at<T>(&self, at: Span, msg: impl Into<String>) -> Res<T> {
        Err(Error::new(at, msg))
    }

    fn err<T>(&self, msg: impl Into<String>) -> Res<T> {
        self.err_at(self.here(), msg)
    }

    fn unexpected<T>(&self, expected: &str) -> Res<T> {
        self.err(format!(
            "expected {expected}, found {}",
            describe(self.peek())
        ))
    }

    fn bump(&mut self) -> &'a Tok {
        let t = self.peek();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn is(&self, p: &str) -> bool {
        is_p(self.peek(), p)
    }

    fn eat(&mut self, p: &str) -> bool {
        let yes = self.is(p);
        if yes {
            self.bump();
        }
        yes
    }

    fn expect(&mut self, p: &str) -> Res<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.unexpected(&format!("`{p}`"))
        }
    }

    fn is_kw(&self, kw: &str) -> bool {
        is_kw(self.peek(), kw)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        let yes = self.is_kw(kw);
        if yes {
            self.bump();
        }
        yes
    }

    fn ident(&mut self, what: &str) -> Res<String> {
        match self.peek() {
            Tok::Ident(s) => {
                self.bump();
                Ok(s.clone())
            }
            _ => self.unexpected(what),
        }
    }

    /// A number, where one names an enum's arm or is a constant's value.
    fn number(&mut self) -> Option<Literal> {
        let n = match self.peek() {
            Tok::Int(n) => Literal::Int(*n),
            Tok::Float(n) => Literal::Float(*n),
            _ => return None,
        };
        self.bump();
        Some(n)
    }

    /// An identifier or a string.
    fn name(&mut self, what: &str) -> Res<String> {
        match self.peek() {
            Tok::Ident(s) | Tok::Str(s) => {
                self.bump();
                Ok(s.clone())
            }
            _ => self.unexpected(what),
        }
    }

    fn string(&mut self, what: &str) -> Res<String> {
        match self.peek() {
            Tok::Str(s) => {
                self.bump();
                Ok(s.clone())
            }
            _ => self.unexpected(what),
        }
    }

    fn is_name_at(&self, n: usize) -> bool {
        matches!(self.peek_at(n), Tok::Ident(_) | Tok::Str(_))
    }

    fn path(&mut self, what: &str) -> Res<Path> {
        let mut base = Base::Lexical;
        if self.is(".") && self.is_name_at(1) {
            self.bump();
            base = Base::Root;
        } else if let (Tok::Str(spec), true) = (self.peek(), is_p(self.peek_at(1), ".")) {
            base = Base::Module(spec.clone());
            self.bump();
            self.bump();
        }
        let mut segments = vec![self.name(what)?];
        while self.is(".") && self.is_name_at(1) {
            self.bump();
            segments.push(self.name(what)?);
        }
        Ok(Path { base, segments })
    }

    /// `a, b, c` up to (not including) `close`, allowing a trailing comma
    /// when `trailing` is set.
    fn list<T>(
        &mut self,
        close: &str,
        trailing: bool,
        mut item: impl FnMut(&mut Self) -> Res<T>,
    ) -> Res<Vec<T>> {
        let mut out = Vec::new();
        if self.is(close) {
            return Ok(out);
        }
        loop {
            out.push(item(self)?);
            if !self.eat(",") {
                break;
            }
            if trailing && self.is(close) {
                break;
            }
        }
        Ok(out)
    }

    pub(super) fn file(&mut self) -> Res<Ir> {
        if !self.eat_kw("ir") {
            return self.err("expected the `ir 1;` header");
        }
        let at = self.here();
        match self.bump() {
            Tok::Int(1) => {}
            Tok::Int(v) => return self.err_at(at, format!("IR version {v}; this reader reads 1")),
            _ => return self.err_at(at, "expected a version number"),
        }
        self.expect(";")?;
        let lib = if self.is_header("lib") {
            self.bump();
            Some(self.header_name()?)
        } else {
            None
        };
        let mut with = Vec::new();
        while self.is_header("with") {
            self.bump();
            with.push(self.header_name()?);
        }
        let mut items = Vec::new();
        while *self.peek() != Tok::Eof {
            items.push(self.decl()?);
        }
        Ok(Ir { lib, with, items })
    }

    /// `kw name;`, rather than a member named `kw`.
    fn is_header(&self, kw: &str) -> bool {
        self.is_kw(kw)
            && matches!(self.peek_at(1), Tok::Ident(_))
            && *self.peek_at(2) == Tok::P(";")
    }

    fn header_name(&mut self) -> Res<String> {
        let name = self.ident("a lib name")?;
        self.expect(";")?;
        Ok(name)
    }

    fn docs(&mut self) -> Option<String> {
        let mut lines: Vec<&str> = Vec::new();
        while let Tok::Doc(d) = self.peek() {
            lines.push(d);
            self.bump();
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn meta(&mut self) -> Res<Meta> {
        let doc = self.docs();
        let span = self.here();
        let mut attrs = Attrs::default();
        while self.is("@") {
            let at = self.here();
            self.bump();
            match self.ident("an attribute name")?.as_str() {
                "js" => {
                    self.expect("(")?;
                    let entries = self.list(")", true, Self::js_entry)?;
                    if entries.is_empty() {
                        return self.err_at(at, "empty `@js()`");
                    }
                    attrs.js.extend(entries);
                    self.expect(")")?;
                }
                "fallback" => attrs.fallback = true,
                "once" => attrs.once = true,
                "feature" => {
                    self.expect("(")?;
                    let names = self.list(")", true, |p| p.string("a feature name"))?;
                    if names.is_empty() {
                        return self.err_at(at, "empty `@feature()`");
                    }
                    attrs.feature.extend(names);
                    self.expect(")")?;
                }
                "deprecated" => {
                    if attrs.deprecated.is_some() {
                        return self.err_at(at, "`@deprecated` is stated twice");
                    }
                    let mut note = None;
                    if self.eat("(") {
                        note = Some(self.string("a deprecation note")?);
                        self.expect(")")?;
                    }
                    attrs.deprecated = Some(Deprecated { note });
                }
                other => return self.err_at(at, format!("unknown attribute `@{other}`")),
            }
        }
        if let Tok::Doc(_) = self.peek() {
            return self.err("a doc comment must come before the attributes");
        }
        Ok(Meta { doc, attrs, span })
    }

    /// The attribute `T!` replaced.
    fn js_null<T>(&self, at: Span) -> Res<T> {
        self.err_at(at, "`@js(null) T?` is written `T!`")
    }

    fn decl(&mut self) -> Res<Decl> {
        let meta = self.meta()?;
        let export = self.is_kw("export")
            && ["namespace", "class", "interface"]
                .iter()
                .any(|k| is_kw(self.peek_at(1), k))
            && self.is_name_at(2);
        if export {
            self.bump();
        }
        let named = self.is_name_at(1);
        if named && self.eat_kw("namespace") {
            let name = self.name("a namespace name")?;
            self.expect("{")?;
            let mut items = Vec::new();
            while !self.eat("}") {
                items.push(self.decl()?);
            }
            return Ok(Decl::Namespace(Namespace {
                meta,
                export,
                name,
                items,
            }));
        }
        // `type interface Name`: an alias named `interface` goes on with
        // `=` or `<`.
        let type_level = !export
            && self.is_kw("type")
            && is_kw(self.peek_at(1), "interface")
            && self.is_name_at(2);
        if type_level {
            self.bump();
        }
        if (named || type_level) && (self.is_kw("class") || self.is_kw("interface")) {
            let kind = if self.eat_kw("class") {
                ClassKind::Class
            } else {
                self.bump();
                if export {
                    return self.err_at(meta.span, "an interface can't be exported");
                }
                ClassKind::Interface
            };
            let mut class = self.class(meta, kind, export)?;
            class.type_level = type_level;
            return Ok(Decl::Class(class));
        }
        if named && self.eat_kw("enum") {
            return self.enumeration(meta).map(Decl::Enum);
        }
        let after = self.peek_at(2);
        let heads = is_p(after, "{") || is_p(after, "<") || is_kw(after, "extends");
        if named && self.is_kw("struct") && heads {
            self.bump();
            let name = self.name("a struct name")?;
            if self.is("<") || self.is_kw("extends") {
                return self.err_at(
                    meta.span,
                    "a struct has no type parameters and no parents (§4)",
                );
            }
            self.expect("{")?;
            let mut fields = Vec::new();
            while !self.eat("}") {
                let meta = self.meta()?;
                let name = self.name("a field name")?;
                self.expect(":")?;
                let ty = self.ty()?;
                self.expect(";")?;
                fields.push(Field { meta, name, ty });
            }
            return Ok(Decl::Struct(Struct { meta, name, fields }));
        }
        if named && self.is_kw("type") && ["=", "<"].iter().any(|p| is_p(self.peek_at(2), p)) {
            self.bump();
            let name = self.name("an alias name")?;
            let tparams = self.tparams()?;
            self.expect("=")?;
            let ty = self.ty()?;
            self.expect(";")?;
            return Ok(Decl::Alias(Alias {
                meta,
                name,
                tparams,
                ty,
            }));
        }
        if self.is_kw("module") && matches!(self.peek_at(1), Tok::Str(_)) {
            self.bump();
            return self.module(meta).map(Decl::Module);
        }
        self.member(meta).map(Decl::Member)
    }

    fn module(&mut self, meta: Meta) -> Res<Module> {
        let spec = self.string("a module specifier")?;
        self.expect("{")?;
        let mut items = Vec::new();
        let mut exports = None;
        while !self.eat("}") {
            if self.is_kw("export") && is_p(self.peek_at(1), "{") {
                let at = self.here();
                self.bump();
                self.bump();
                let names = self.list("}", false, |p| {
                    let name = p.name("an exported declaration")?;
                    let alias = if p.eat_kw("as") {
                        Some(p.name("an export name")?)
                    } else {
                        None
                    };
                    Ok(ExportName { name, alias })
                })?;
                self.expect("}")?;
                self.expect(";")?;
                if names.is_empty() {
                    return self.err_at(at, "an empty export list");
                }
                exports = Some(names);
                self.expect("}")?;
                break;
            }
            items.push(self.decl()?);
        }
        Ok(Module {
            meta,
            spec,
            items,
            exports,
        })
    }

    fn class(&mut self, meta: Meta, kind: ClassKind, export: bool) -> Res<Class> {
        let name = self.name("a class name")?;
        let tparams = self.tparams()?;
        let mut extends = Vec::new();
        if self.eat_kw("extends") {
            loop {
                extends.push(self.typeref()?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        let mut implements = Vec::new();
        if kind == ClassKind::Class && self.eat_kw("implements") {
            loop {
                implements.push(self.typeref()?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.expect("{")?;
        let mut assoc = Vec::new();
        let mut members = Vec::new();
        while !self.eat("}") {
            let meta = self.meta()?;
            if self.is_kw("type") && self.is_name_at(1) && is_p(self.peek_at(2), "=") {
                self.bump();
                assoc.push(self.assoc(meta)?);
                continue;
            }
            members.push(self.member(meta)?);
        }
        Ok(Class {
            meta,
            kind,
            type_level: false,
            export,
            name,
            tparams,
            extends,
            implements,
            assoc,
            members,
        })
    }

    /// `Name = match P { A => T, B => U };`, after `type`.
    fn assoc(&mut self, meta: Meta) -> Res<Assoc> {
        let name = self.name("an associated type name")?;
        self.expect("=")?;
        if !self.eat_kw("match") {
            return self.unexpected("`match`");
        }
        let param = self.ident("a type parameter")?;
        let at = self.here();
        self.expect("{")?;
        let rows = self.list("}", true, |p| {
            let key = p.ty()?;
            p.expect("=>")?;
            Ok((key, p.ty()?))
        })?;
        if rows.is_empty() {
            return self.err_at(at, "an empty `match`");
        }
        self.expect("}")?;
        self.expect(";")?;
        Ok(Assoc {
            meta,
            name,
            param,
            rows,
        })
    }

    fn tparams(&mut self) -> Res<Vec<TypeParam>> {
        if !self.eat("<") {
            return Ok(Vec::new());
        }
        let params = self.list(">", false, |p| {
            let name = p.ident("a type parameter")?;
            let bound = if p.eat(":") {
                Some(Bound::Subtype(p.ty()?))
            } else if p.eat_kw("in") {
                if p.eat_kw("keyof") {
                    Some(Bound::KeyOf(p.ty()?))
                } else {
                    p.expect("(")?;
                    let set = p.list(")", false, Self::ty)?;
                    p.expect(")")?;
                    if set.is_empty() {
                        return p.err("an empty concrete bound");
                    }
                    Some(Bound::In(set))
                }
            } else {
                None
            };
            let default = if p.eat("=") { Some(p.ty()?) } else { None };
            Ok(TypeParam {
                name,
                bound,
                default,
            })
        })?;
        self.expect(">")?;
        if params.is_empty() {
            return self.err("an empty type parameter list");
        }
        Ok(params)
    }

    fn enumeration(&mut self, meta: Meta) -> Res<Enum> {
        let name = self.name("an enum name")?;
        let mut carrier = None;
        let mut extends = Vec::new();
        if self.eat(":") {
            let at = self.here();
            let t = self.ident("an integer carrier")?;
            match Scalar::from_name(&t).filter(|s| s.is_int_carrier()) {
                Some(s) => carrier = Some(s),
                None => return self.err_at(at, format!("`{t}` is not an integer carrier")),
            }
        } else if self.eat_kw("extends") {
            loop {
                extends.push(self.path("a base enum")?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.expect("{")?;
        let mut arms = Vec::new();
        let mut members = Vec::new();
        while !self.eat("}") {
            let meta = self.meta()?;
            if self.is_kw("static") {
                members.push(self.member(meta)?);
                continue;
            }
            let at_name = self.here();
            let mut meta = meta;
            let name = match self.number() {
                Some(n) => {
                    if meta.attrs.js.literal().is_some() {
                        return self.err_at(
                            at_name,
                            "an arm named by a number has that number as its literal",
                        );
                    }
                    let name = super::print::literal(&n);
                    meta.attrs.js.push(JsEntry::Literal(n));
                    name
                }
                None => self.name("an arm name")?,
            };
            let mut payload = Vec::new();
            let at = self.here();
            if self.eat("(") {
                payload = self.list(")", false, Self::ty)?;
                if payload.is_empty() {
                    return self.err_at(at, "an empty payload; write a unit arm without `()`");
                }
                self.expect(")")?;
            }
            let value = if self.eat("=") {
                if self.eat(".") {
                    Some(ArmValue::Alias(match self.number() {
                        Some(n) => super::print::literal(&n),
                        None => self.name("an arm name")?,
                    }))
                } else if let Tok::Int(n) = self.peek() {
                    self.bump();
                    Some(ArmValue::Int(*n))
                } else {
                    return self.unexpected("an integer or `.Arm`");
                }
            } else {
                None
            };
            self.expect(";")?;
            arms.push(Arm {
                meta,
                name,
                payload,
                value,
            });
        }
        Ok(Enum {
            meta,
            name,
            carrier,
            extends,
            arms,
            members,
        })
    }

    /// A modifier keyword is a modifier unless it is itself the member name.
    fn modifier(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) && !is_p(self.peek_at(1), "(") && !is_p(self.peek_at(1), "<") {
            self.bump();
            true
        } else {
            false
        }
    }

    fn member(&mut self, meta: Meta) -> Res<Member> {
        let export = self.modifier("export");
        let is_static = self.modifier("static");
        if self.is_kw("const") && self.is_name_at(1) && is_p(self.peek_at(2), ":") {
            self.bump();
            let name = self.name("a constant name")?;
            self.expect(":")?;
            let result = self.ty()?;
            self.expect("=")?;
            let Some(value) = self.number() else {
                return self.unexpected("a number");
            };
            self.expect(";")?;
            return Ok(Member {
                meta,
                export,
                is_static,
                kind: MemberKind::Const(name, value),
                tparams: Vec::new(),
                params: Vec::new(),
                result,
                throws: None,
            });
        }
        let accessor = self.is_name_at(1) && is_p(self.peek_at(2), "(");
        let (kind, tparams) = if accessor && self.eat_kw("get") {
            (MemberKind::Get(self.name("a property name")?), Vec::new())
        } else if accessor && self.eat_kw("set") {
            (MemberKind::Set(self.name("a property name")?), Vec::new())
        } else if self.is_kw("new") && is_p(self.peek_at(1), "(") {
            self.bump();
            (MemberKind::New(None), Vec::new())
        } else if accessor && self.eat_kw("new") {
            (
                MemberKind::New(Some(self.name("a constructor name")?)),
                Vec::new(),
            )
        } else {
            let name = self.name("a member")?;
            (MemberKind::Method(name), self.tparams()?)
        };
        self.expect("(")?;
        let mut rest = false;
        let params = self.list(")", false, |p| {
            if rest {
                return p.err("a rest parameter `...name: T` must be the last parameter");
            }
            let param = p.param()?;
            rest = param.rest;
            Ok(param)
        })?;
        self.expect(")")?;
        let result = match kind {
            MemberKind::Get(_) => {
                if !params.is_empty() {
                    return self.err_at(params[0].span, "a getter takes no parameters");
                }
                self.expect(":")?;
                self.ty()?
            }
            MemberKind::Set(_) if params.len() > 1 => {
                return self.err_at(params[1].span, "a setter takes at most one parameter");
            }
            MemberKind::Method(_) if self.eat(":") => self.ty()?,
            _ => Type::Unit,
        };
        let throws = self.throws()?;
        self.expect(";")?;
        Ok(Member {
            meta,
            export,
            is_static,
            kind,
            tparams,
            params,
            result,
            throws,
        })
    }

    fn throws(&mut self) -> Res<Option<Path>> {
        if !self.eat_kw("throws") {
            return Ok(None);
        }
        if self.is_name_at(0) || self.is(".") && self.is_name_at(1) {
            self.path("an error enum").map(Some)
        } else {
            Ok(Some(Path::err()))
        }
    }

    /// A function type's `throws`, also in the canonical spelling's
    /// `|throws:E` (§3).
    fn fn_throws(&mut self) -> Res<Option<Path>> {
        if self.is("|") && is_kw(self.peek_at(1), "throws") && is_p(self.peek_at(2), ":") {
            self.bump();
            self.bump();
            self.bump();
            return self.path("an error enum").map(Some);
        }
        self.throws()
    }

    fn param(&mut self) -> Res<Param> {
        let span = self.here();
        let (mut once, mut unshared) = (false, false);
        while self.is("@") {
            let at = self.here();
            self.bump();
            match self.ident("an attribute name")?.as_str() {
                "js" => {
                    self.expect("(")?;
                    if self.eat_kw("unshared") {
                        unshared = true;
                    } else if self.is_kw("null") {
                        return self.js_null(at);
                    } else {
                        return self.err_at(at, "only `@js(unshared)` is allowed on a parameter");
                    }
                    self.expect(")")?;
                }
                "once" => once = true,
                other => {
                    return self.err_at(at, format!("`@{other}` is not allowed on a parameter"))
                }
            }
        }
        let rest = self.eat("...");
        let name = self.name("a parameter name")?;
        self.expect(":")?;
        // `union` is a name: a type follows no name.
        let flag = matches!(self.peek_at(1), Tok::Ident(_) | Tok::Str(_) | Tok::P("("));
        if self.is_kw("union") && flag {
            return self.err(
                "a parameter has no `union` flag: one of a payload enum has its arm variants (§7)",
            );
        }
        let ty = self.ty()?;
        Ok(Param {
            name,
            ty,
            once,
            unshared,
            rest,
            span,
        })
    }

    pub(super) fn end(&mut self) -> Res<()> {
        match self.peek() {
            Tok::Eof => Ok(()),
            _ => self.unexpected("the end of the input"),
        }
    }

    /// A type: one arm, or a union of them (§3). A lookup by a key left
    /// open that ends it states what it reads as, `M[K] = T` (§13).
    pub(super) fn ty(&mut self) -> Res<Type> {
        let (first, indexed) = self.arm_indexed()?;
        // `|throws:` is a function type's, in the canonical spelling.
        let more =
            |p: &Self| p.is("|") && !(is_kw(p.peek_at(1), "throws") && is_p(p.peek_at(2), ":"));
        if !more(self) {
            return match first {
                Type::Index(m, k, None)
                    if indexed && self.is("=") && crate::keyed::open_key(&m, &k) =>
                {
                    self.bump();
                    let top = self.ty()?;
                    Ok(Type::Index(m, k, Some(Box::new(top))))
                }
                first => Ok(first),
            };
        }
        let mut arms = vec![first];
        while more(self) {
            self.bump();
            arms.push(self.arm()?);
        }
        Ok(Type::Union(arms))
    }

    fn arm(&mut self) -> Res<Type> {
        self.arm_indexed().map(|(t, _)| t)
    }

    /// An arm, and whether an index written here ends it.
    fn arm_indexed(&mut self) -> Res<(Type, bool)> {
        if self.is("@")
            && is_kw(self.peek_at(1), "js")
            && is_p(self.peek_at(2), "(")
            && is_kw(self.peek_at(3), "null")
        {
            return Ok((self.js_null(self.here())?, false));
        }
        let mut t = self.prefix()?;
        let mut indexed = false;
        loop {
            if self.is("?") || self.is("!") {
                let null = self.is("!");
                // Each empty is written once, `?` first: a key is read
                // unvalidated.
                if matches!(&t, Type::Nullable(_, n) if !null || *n) {
                    return self.err("a type's empties are `?`, `!` or `?!`");
                }
                self.bump();
                t = Type::Nullable(Box::new(t), null);
                indexed = false;
            } else if self.eat_brackets() {
                t = Type::Vec(Box::new(t));
                indexed = false;
            } else if self.eat("[") {
                let k = self.ty()?;
                self.expect("]")?;
                t = Type::Index(Box::new(t), Box::new(k), None);
                indexed = true;
            } else {
                return Ok((t, indexed));
            }
        }
    }

    fn eat_brackets(&mut self) -> bool {
        let at = self.is("[") && is_p(self.peek_at(1), "]");
        if at {
            self.bump();
            self.bump();
        }
        at
    }

    /// `*` and `*mut` take a whole `T[]`.
    fn whole_vec(&mut self, what: &str) -> Res<Box<Type>> {
        let elem = self.primary()?;
        if !self.eat_brackets() {
            return self.err(format!("`{what}` applies to a whole `T[]`"));
        }
        Ok(Box::new(elem))
    }

    fn prefix(&mut self) -> Res<Type> {
        if self.eat("*") {
            let mutable = self.eat_kw("mut");
            // `*mut:` is the canonical spelling's (§3).
            if mutable {
                self.eat(":");
            }
            if !mutable && self.eat_kw("buffer") {
                return Ok(Type::View {
                    mutable,
                    elem: Box::new(Type::Buffer),
                });
            }
            let elem = self.whole_vec(if mutable { "*mut" } else { "*" })?;
            return Ok(Type::View { mutable, elem });
        }
        if self.is_kw("mut") && (self.is_name_at(1) || is_p(self.peek_at(1), "(")) {
            return self.err("`mut T[]` is written `*mut T[]`");
        }
        if self.is_kw("fn") && is_p(self.peek_at(1), "(") {
            self.bump();
            self.bump();
            let mut rest = false;
            let params = self.list(")", false, |p| {
                if rest {
                    return p.err("a rest parameter `...arr<T>` must be the last parameter");
                }
                rest = p.eat("...");
                p.ty()
            })?;
            self.expect(")")?;
            let result = if self.eat("->") {
                self.ty()?
            } else {
                Type::Unit
            };
            let throws = self.fn_throws()?;
            return Ok(Type::Fn(Box::new(FnType {
                params,
                rest,
                result,
                throws,
            })));
        }
        self.primary()
    }

    /// `<T>`.
    fn angle1(&mut self) -> Res<Type> {
        self.expect("<")?;
        let t = self.ty()?;
        self.expect(">")?;
        Ok(t)
    }

    /// `<A, B, ...>`, at least one.
    fn angles(&mut self) -> Res<Vec<Type>> {
        self.expect("<")?;
        let ts = self.list(">", false, Self::ty)?;
        if ts.is_empty() {
            return self.err("an empty type argument list");
        }
        self.expect(">")?;
        Ok(ts)
    }

    fn primary(&mut self) -> Res<Type> {
        if self.is("(") {
            let at = self.here();
            self.bump();
            if self.is(")") {
                return self.err_at(at, "`()` is not a type; tuples have at least one element");
            }
            let first = self.ty()?;
            if self.eat(")") {
                return Ok(first);
            }
            self.expect(",")?;
            let mut elems = vec![first];
            if !self.eat(")") {
                elems.extend(self.list(")", false, Self::ty)?);
                self.expect(")")?;
            }
            return Ok(Type::Tuple(elems));
        }
        // A string not heading a path is a literal type; a type of that
        // name is written `."name"`.
        let lit = match self.peek() {
            Tok::Str(s) if !is_p(self.peek_at(1), ".") => Some(Literal::Str(s.clone())),
            Tok::Int(n) => Some(Literal::Int(*n)),
            Tok::Float(n) => Some(Literal::Float(*n)),
            Tok::Ident(s) if s == "true" || s == "false" => Some(Literal::Bool(s == "true")),
            _ => None,
        };
        if let Some(lit) = lit {
            self.bump();
            return Ok(Type::Lit(lit));
        }
        let Tok::Ident(id) = self.peek() else {
            if matches!(self.peek(), Tok::Str(_)) || self.is(".") && self.is_name_at(1) {
                return self.typeref().map(Type::Named);
            }
            return self.unexpected("a type");
        };
        let angled = is_p(self.peek_at(1), "<");
        if let Some(s) = Scalar::from_name(id) {
            self.bump();
            return Ok(Type::Scalar(s));
        }
        if let Some(s) = Scalar::from_box_name(id) {
            self.bump();
            return Ok(Type::ScalarBox(s));
        }
        let simple = match id.as_str() {
            "unit" => Some(Type::Unit),
            "never" => Some(Type::Never),
            "str" => Some(Type::Str),
            "buffer" => Some(Type::Buffer),
            "Str" => Some(Type::StrBox),
            "bigint" => Some(Type::BigInt),
            "BigInt" => Some(Type::BigIntBox),
            "Unit" => Some(Type::UnitBox),
            "Any" => Some(Type::Any),
            _ => None,
        };
        if let Some(t) = simple {
            self.bump();
            return Ok(t);
        }
        if angled {
            let wrap: Option<fn(Box<Type>) -> Type> = match id.as_str() {
                "arr" => Some(Type::Array),
                "Vec" => Some(Type::VecBox),
                "Arr" => Some(Type::ArrBox),
                _ => None,
            };
            if let Some(wrap) = wrap {
                self.bump();
                return Ok(wrap(Box::new(self.angle1()?)));
            }
            match id.as_str() {
                "Tuple" => {
                    self.bump();
                    return Ok(Type::TupleBox(self.angles()?));
                }
                "future" => {
                    self.bump();
                    self.expect("<")?;
                    let value = self.ty()?;
                    let error = if self.eat(",") {
                        self.path("an error enum")?
                    } else {
                        Path::err()
                    };
                    self.expect(">")?;
                    return Ok(Type::Future(Box::new(value), error));
                }
                _ => {}
            }
        }
        if matches!(
            id.as_str(),
            "arr" | "Vec" | "Arr" | "Tuple" | "future" | "fn"
        ) {
            return self.err(format!("`{id}` needs type arguments"));
        }
        // A lone `mut` is the prefix without its `T[]`; `mut.A` is a path.
        if id == "mut" && !(is_p(self.peek_at(1), ".") && self.is_name_at(2)) {
            return self.err("`mut` applies to a whole `T[]`");
        }
        self.typeref().map(Type::Named)
    }

    fn typeref(&mut self) -> Res<TypeRef> {
        let path = self.path("a type")?;
        let args = if self.is("<") {
            self.angles()?
        } else {
            Vec::new()
        };
        Ok(TypeRef { path, args })
    }

    fn js_entry(&mut self) -> Res<JsEntry> {
        if self.is_kw("null") && matches!(self.peek_at(1), Tok::P(",") | Tok::P(")")) {
            return self.js_null(self.here());
        }
        if matches!(self.peek_at(1), Tok::P(",") | Tok::P(")"))
            || matches!(self.peek(), Tok::Str(_))
        {
            if let Some(l) = self.try_literal() {
                return Ok(JsEntry::Literal(l));
            }
        }
        let keyed = is_p(self.peek_at(1), "=");
        let bare = matches!(self.peek_at(1), Tok::P(",") | Tok::P(")"));
        let Tok::Ident(id) = self.peek() else {
            return self.unexpected("a `@js` entry");
        };
        match id.as_str() {
            "name" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::Name(self.string("a JS name")?))
            }
            "symbol" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::Symbol(self.ident("a well-known symbol")?))
            }
            "this" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::This(self.ident("a parameter")?))
            }
            "args" | "super" if keyed => {
                let is_args = id == "args";
                self.bump();
                self.bump();
                self.expect("(")?;
                let t = self.list(")", true, Self::elem)?;
                self.expect(")")?;
                Ok(if is_args {
                    JsEntry::Args(t)
                } else {
                    JsEntry::Super(t)
                })
            }
            "cancel" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::Cancel(self.expr()?))
            }
            "new" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::New(self.path("a JS value")?))
            }
            "let" if matches!(self.peek_at(1), Tok::Ident(_)) && is_p(self.peek_at(2), "=") => {
                self.bump();
                let name = self.ident("a binding")?;
                self.bump();
                Ok(JsEntry::Let(name, self.expr()?))
            }
            "object" if bare => {
                self.bump();
                Ok(JsEntry::Object(Expr::object(Vec::new())))
            }
            "object" if keyed => {
                self.bump();
                self.bump();
                Ok(JsEntry::Object(self.expr()?))
            }
            "index" if bare => {
                self.bump();
                Ok(JsEntry::Index)
            }
            "delete" if bare => {
                self.bump();
                Ok(JsEntry::Delete)
            }
            "call" if bare => {
                self.bump();
                Ok(JsEntry::Call)
            }
            "getter" if bare => {
                self.bump();
                Ok(JsEntry::Getter)
            }
            "setter" if bare => {
                self.bump();
                Ok(JsEntry::Setter)
            }
            "optional" if bare => {
                self.bump();
                Ok(JsEntry::Optional)
            }
            "instance" if keyed => {
                self.bump();
                self.bump();
                let mut preds = Vec::new();
                loop {
                    let of = match self.is("[") {
                        true => None,
                        false => Some(self.path("a class")?),
                    };
                    let mut props = Vec::new();
                    if self.eat("[") {
                        // Brackets that test nothing print as nothing,
                        // which with no class is no test.
                        if of.is_none() && self.is("]") {
                            return self.unexpected("a property");
                        }
                        props = self.list("]", false, |p| {
                            let k = p.ident("a property")?;
                            let holds = if p.eat("=") {
                                Holds::Lit(p.literal()?)
                            } else if p.eat(":") {
                                Holds::Kind(p.kind()?)
                            } else {
                                Holds::There
                            };
                            Ok((k, holds))
                        })?;
                        self.expect("]")?;
                    }
                    preds.push(InstancePred { of, props });
                    if !self.eat("|") {
                        break;
                    }
                }
                Ok(JsEntry::Instance(preds))
            }
            _ => self.unexpected("a `@js` entry"),
        }
    }

    /// The kind of a property (§4): a word, or else a class's path. A
    /// class of a word's name is quoted, as a type of one is.
    fn kind(&mut self) -> Res<PropKind> {
        if let (Tok::Ident(word), false) = (self.peek(), is_p(self.peek_at(1), ".")) {
            if let Some(kind) = PropKind::of_word(word) {
                self.bump();
                return Ok(kind);
            }
            if is_builtin_name(word) {
                return self.err(format!(
                    "`{word}` is no kind: one is `str`, `f64`, `bool`, `bigint`, `arr` or a class"
                ));
            }
        }
        match self.peek() {
            Tok::Ident(_) | Tok::Str(_) => Ok(PropKind::Class(self.path("a kind")?)),
            Tok::P(".") => Ok(PropKind::Class(self.path("a kind")?)),
            _ => self.unexpected("a kind"),
        }
    }

    fn try_literal(&mut self) -> Option<Literal> {
        let lit = match self.peek() {
            Tok::Str(s) => Literal::Str(s.clone()),
            Tok::Int(n) => Literal::Int(*n),
            Tok::Float(n) => Literal::Float(*n),
            Tok::Ident(s) if s == "true" => Literal::Bool(true),
            Tok::Ident(s) if s == "false" => Literal::Bool(false),
            Tok::Ident(s) if s == "null" => Literal::Null,
            _ => return None,
        };
        self.bump();
        Some(lit)
    }

    fn literal(&mut self) -> Res<Literal> {
        match self.try_literal() {
            Some(l) => Ok(l),
            None => self.unexpected("a literal"),
        }
    }

    fn elem(&mut self) -> Res<Expr> {
        if self.eat("...") {
            return Ok(Expr::Spread(self.ident("a sequence parameter")?));
        }
        self.expr()
    }

    fn expr(&mut self) -> Res<Expr> {
        if let Some(l) = self.try_literal() {
            return Ok(Expr::Lit(l));
        }
        if self.eat("[") {
            let elems = self.list("]", false, Self::expr)?;
            self.expect("]")?;
            return Ok(Expr::Array(elems));
        }
        if self.is("{") {
            return self.fill(None);
        }
        let id = self.ident("an expression")?;
        if self.eat("?") {
            return self.fill(Some(id));
        }
        let mut path = vec![id];
        while self.is(".") && self.is_name_at(1) {
            self.bump();
            path.push(self.name("a member")?);
        }
        if path == ["undefined"] && !self.is("(") {
            return Ok(Expr::Undefined);
        }
        let call = if self.eat("(") {
            let args = self.list(")", false, Self::expr)?;
            self.expect(")")?;
            Some(args)
        } else {
            None
        };
        Ok(Expr::Ref { path, call })
    }

    fn fill(&mut self, over: Option<String>) -> Res<Expr> {
        self.expect("{")?;
        let fields = self.list("}", true, |p| {
            let k = p.name("a field")?;
            p.expect("=")?;
            Ok((k, p.expr()?))
        })?;
        self.expect("}")?;
        Ok(Expr::Fill { over, fields })
    }
}

fn is_p(t: &Tok, p: &str) -> bool {
    matches!(t, Tok::P(q) if *q == p)
}

fn is_kw(t: &Tok, kw: &str) -> bool {
    matches!(t, Tok::Ident(s) if s == kw)
}
