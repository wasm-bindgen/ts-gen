//! Which interfaces the source reads as a map alone (LOWERING.md,
//! "Reach").
//!
//! A reference to a declaration is a value's unless it is written as the
//! operand of a `keyof`, the object of an indexed access, a parent of an
//! interface that is itself a map, or a type argument at a parameter its
//! generic reads as a map alone. A type parameter of a class or an
//! interface is held to the same: every reference to it is one of those.
//! Both are the greatest sets that hold, each parameter and each
//! interface a map until one reference says otherwise.
//!
//! The walk is of every file as it is written, so no conversion of a
//! type has to hand a reference on. What a name is, is the parse's to
//! say: each reference is kept with the scope its statement is populated
//! in and resolved through the registry once every file is merged, so a
//! declaration is the one the parse merges it into. A type parameter is
//! bound by where it is written, which the syntax alone decides.

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::*;
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, Span};

use crate::context::{GlobalContext, TypeId};
use crate::ir::TypeKind;
use crate::parse::scope::{ScopeArena, ScopeId};
use crate::parse::types::collect_type_name_path;

/// A name as a statement writes it. With no scope, the parse populated
/// no statement it is written in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Written {
    scope: Option<ScopeId>,
    path: Vec<String>,
}

/// What a reference names.
#[derive(Clone, Debug)]
enum Named {
    Decl(Written),
    /// A type parameter of a declaration, by its position.
    Param(Written, usize),
}

/// How a reference is read where it is written.
#[derive(Clone, Debug)]
enum How {
    KeyOf,
    Index,
    /// An argument of a generic, by its position: read as the generic
    /// reads that parameter.
    Arg(Written, usize),
    /// A parent of an interface: a map's where that interface is one.
    Parent(Written),
    Value,
}

/// A reference, with the class, interface or alias it is written in:
/// none for one of a function's or a variable's, which exist at runtime.
#[derive(Clone, Debug)]
struct Ref {
    names: Named,
    how: How,
    holder: Option<Written>,
}

/// Every reference the files parsed so far write.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reads {
    refs: Vec<Ref>,
    /// The names a `@throws` tag and a `@retype` member write, which an
    /// `--annotate` side file has the input's members name.
    tagged: Vec<Vec<String>>,
    /// The type parameters each block of a declaration is written with.
    blocks: Vec<(Written, usize)>,
}

impl Reads {
    /// A value of `name`, as `scope` resolves it, exists at runtime.
    pub(crate) fn value(&mut self, scope: ScopeId, name: &str) {
        let scope = Some(scope);
        let path = name.split('.').map(str::to_string).collect();
        self.refs.push(Ref {
            names: Named::Decl(Written { scope, path }),
            how: How::Value,
            holder: None,
        });
    }

    /// What the `@throws` tags and the `@retype` members of an
    /// `--annotate` side file name, the input's members throw and are
    /// typed: the side file resolves no name of the input, so each is
    /// one the registry doesn't resolve.
    pub(crate) fn annotated_by(&mut self, side: &Reads) {
        for path in &side.tagged {
            self.refs.push(Ref {
                names: Named::Decl(Written {
                    scope: None,
                    path: path.clone(),
                }),
                how: How::Value,
                holder: None,
            });
        }
    }
}

/// Reads every reference `program` writes, `source` being its text.
pub(crate) fn read(
    program: &Program<'_>,
    source: &str,
    file: ScopeId,
    scopes: &ScopeArena,
    reads: &mut Reads,
) {
    read_from(program, source, file, None, scopes, reads);
}

/// Reads every reference of a `program` whose statements are all read in
/// `scope`: a `--provides` file, which declares nothing of the input.
pub(crate) fn read_within(
    program: &Program<'_>,
    source: &str,
    scope: ScopeId,
    scopes: &ScopeArena,
    reads: &mut Reads,
) {
    read_from(program, source, scope, Some(scope), scopes, reads);
}

fn read_from(
    program: &Program<'_>,
    source: &str,
    file: ScopeId,
    within: Option<ScopeId>,
    scopes: &ScopeArena,
    reads: &mut Reads,
) {
    let content = |c: &Comment| {
        let content = c.content_span();
        &source[content.start as usize..content.end as usize]
    };
    // A member's JSDoc names what it throws, a value: `@throws {T}`.
    let thrown = |c: &Comment| {
        let names = match c.is_jsdoc() && content(c).contains("@throws") {
            true => crate::parse::docs::thrown(content(c)),
            false => Vec::new(),
        };
        let paths = names
            .iter()
            .map(|n| n.split('.').map(str::to_string).collect());
        (c.attached_to, paths.collect::<Vec<Vec<String>>>())
    };
    let retyped = |c: &&Comment| c.is_jsdoc() && content(c).contains("@retype");
    let mut walk = Walk {
        scopes,
        file,
        within,
        thrown: program.comments.iter().map(thrown).collect(),
        retyped: program
            .comments
            .iter()
            .filter(retyped)
            .map(|c| c.attached_to)
            .collect(),
        retyping: None,
        reads,
        scope: None,
        holder: None,
        bound: Vec::new(),
        marks: Vec::new(),
        how: None,
        mapped_keys: false,
    };
    walk.visit_program(program);
    walk.throws(0..walk.thrown.len());
}

struct Walk<'s> {
    scopes: &'s ScopeArena,
    /// The scope of the file the walk is of.
    file: ScopeId,
    /// The scope of every statement, where the parse populates none.
    within: Option<ScopeId>,
    /// What each comment's `@throws` tags name, by what the comment is
    /// attached to, until the statement it is in takes them.
    thrown: Vec<(u32, Vec<Vec<String>>)>,
    /// Where each member a `@retype` tag is attached to starts, and the
    /// span of the one the walk is in.
    retyped: Vec<u32>,
    retyping: Option<Span>,
    reads: &'s mut Reads,
    /// The scope the statement the walk is in was populated in.
    scope: Option<ScopeId>,
    /// The class, interface or alias the walk is in.
    holder: Option<Written>,
    /// The type parameters in scope, innermost last: a declaration's with
    /// the declaration and its position, a signature's own with none.
    bound: Vec<(String, Option<(Written, usize)>)>,
    /// How many `bound` each signature the walk is in started with.
    marks: Vec<usize>,
    /// How the reference the walk is about to visit is read.
    how: Option<How>,
    /// The walk is in the keys a mapped type is over.
    mapped_keys: bool,
}

fn signature(kind: AstKind<'_>) -> bool {
    matches!(
        kind,
        AstKind::Function(_)
            | AstKind::ArrowFunctionExpression(_)
            | AstKind::TSMethodSignature(_)
            | AstKind::TSCallSignatureDeclaration(_)
    )
}

/// The path a class's parent is written as, when it is one.
fn expression_path(e: &Expression<'_>) -> Option<Vec<String>> {
    match e {
        Expression::Identifier(id) => Some(vec![id.name.to_string()]),
        Expression::StaticMemberExpression(m) => {
            let mut path = expression_path(&m.object)?;
            path.push(m.property.name.to_string());
            Some(path)
        }
        _ => None,
    }
}

fn type_name_path(name: &TSTypeName<'_>) -> Option<Vec<String>> {
    if matches!(name, TSTypeName::ThisExpression(_)) {
        return None;
    }
    let (head, rest) = collect_type_name_path(name);
    Some(std::iter::once(head).chain(rest).collect())
}

impl<'a> Walk<'_> {
    fn written(&self, path: Vec<String>) -> Written {
        Written {
            scope: self.scope,
            path,
        }
    }

    /// Binds `ps`, a declaration's where `binder` is one, and reads their
    /// bounds. A default is the argument where none is written.
    fn bind(&mut self, ps: Option<&TSTypeParameterDeclaration<'a>>, binder: Option<&Written>) {
        let Some(ps) = ps else {
            return;
        };
        for (j, p) in ps.params.iter().enumerate() {
            let of = binder.map(|b| (b.clone(), j));
            self.bound.push((p.name.name.to_string(), of));
        }
        for (j, p) in ps.params.iter().enumerate() {
            if let Some(bound) = &p.constraint {
                self.visit_ts_type(bound);
            }
            match (&p.default, binder) {
                (Some(default), Some(b)) => self.read_as(default, How::Arg(b.clone(), j)),
                (Some(default), None) => self.visit_ts_type(default),
                (None, _) => {}
            }
        }
    }

    /// Visits `ty`, read as `how` where it is a reference itself.
    fn read_as(&mut self, ty: &TSType<'a>, how: How) {
        if matches!(ty.without_parenthesized(), TSType::TSTypeReference(_)) {
            self.how = Some(how);
        }
        self.visit_ts_type(ty);
        self.how = None;
    }

    fn reference(&mut self, path: Vec<String>, how: How) {
        if let [name] = &path[..] {
            if let Some((_, of)) = self.bound.iter().rev().find(|(bound, _)| bound == name) {
                // A signature's own parameter is a value whatever names it.
                if let Some((decl, j)) = of.clone() {
                    self.push(Named::Param(decl, j), how);
                }
                return;
            }
        }
        self.push(Named::Decl(self.written(path)), how);
    }

    fn push(&mut self, names: Named, how: How) {
        if let (Some(_), Named::Decl(named)) = (self.retyping, &names) {
            self.reads.tagged.push(named.path.clone());
        }
        let holder = self.holder.clone();
        self.reads.refs.push(Ref { names, how, holder });
    }

    /// Reads what the comments `at` name as thrown, in the scope of the
    /// statement the walk is in.
    fn throws(&mut self, at: std::ops::Range<usize>) {
        for i in at {
            for path in std::mem::take(&mut self.thrown[i].1) {
                self.reads.tagged.push(path.clone());
                self.reads.refs.push(Ref {
                    names: Named::Decl(self.written(path)),
                    how: How::Value,
                    holder: None,
                });
            }
        }
    }

    /// Walks a class, an interface or an alias as what its references are
    /// written in.
    fn held(&mut self, decl: Option<Written>, walk: impl FnOnce(&mut Self)) {
        let outer = (self.bound.len(), std::mem::replace(&mut self.holder, decl));
        walk(self);
        self.bound.truncate(outer.0);
        self.holder = outer.1;
    }

    fn args(&mut self, of: Option<Vec<String>>, args: Option<&TSTypeParameterInstantiation<'a>>) {
        let Some(args) = args else {
            return;
        };
        // A type parameter takes no arguments, and a name the walk reads
        // none of says nothing of its own. Nor does a declaration of a
        // name the parse reads itself, whose arguments it reads as values.
        let generic = of.filter(|path| match &path[..] {
            [name] => {
                !self.bound.iter().any(|(bound, _)| bound == name)
                    && !crate::parse::types::reads_by_name(name)
            }
            _ => true,
        });
        for (i, arg) in args.params.iter().enumerate() {
            match &generic {
                Some(path) => self.read_as(arg, How::Arg(self.written(path.clone()), i)),
                None => self.visit_ts_type(arg),
            }
        }
    }

    fn block(&mut self, decl: &Written, ps: Option<&TSTypeParameterDeclaration<'a>>) {
        let params = ps.map_or(0, |ps| ps.params.len());
        self.reads.blocks.push((decl.clone(), params));
    }

    /// Binds the parameters of a construct signature's own. One that is
    /// an argument of the result, `new <T>(x: T): Slot<T>`, is that
    /// parameter of what is built, so that a value it takes is one of
    /// the result's: the lowering reads such a signature as the class's
    /// constructor where it identifies the two, and the walk wherever
    /// the result is written so, which is no less.
    fn bind_constructed(
        &mut self,
        ps: Option<&TSTypeParameterDeclaration<'a>>,
        result: Option<&TSType<'a>>,
    ) {
        let Some(ps) = ps else {
            return;
        };
        let built = result.and_then(|result| match result.without_parenthesized() {
            TSType::TSTypeReference(r) => {
                Some((type_name_path(&r.type_name)?, r.type_arguments.as_ref()?))
            }
            _ => None,
        });
        let names = |arg: &TSType<'a>, p: &TSTypeParameter<'a>| match arg.without_parenthesized() {
            TSType::TSTypeReference(r) if r.type_arguments.is_none() => {
                matches!(&r.type_name, TSTypeName::IdentifierReference(id) if id.name == p.name.name)
            }
            _ => false,
        };
        let outer = self.bound.len();
        for p in &ps.params {
            let of = built.as_ref().and_then(|(path, args)| {
                let at = args.params.iter().position(|arg| names(arg, p))?;
                Some((self.written(path.clone()), at))
            });
            self.bound.push((p.name.name.to_string(), of));
        }
        for (j, p) in ps.params.iter().enumerate() {
            if let Some(bound) = &p.constraint {
                self.visit_ts_type(bound);
            }
            // A default is the argument of the result where it is one.
            match (&p.default, self.bound[outer + j].1.clone()) {
                (Some(default), Some((of, at))) => self.read_as(default, How::Arg(of, at)),
                (Some(default), None) => self.visit_ts_type(default),
                (None, _) => {}
            }
        }
    }
}

impl<'a> Visit<'a> for Walk<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if signature(kind) {
            self.marks.push(self.bound.len());
        }
        if self.retyping.is_none() && self.retyped.contains(&kind.span().start) {
            self.retyping = Some(kind.span());
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if self.retyping == Some(kind.span()) {
            self.retyping = None;
        }
        if signature(kind) {
            let bound = self.marks.pop().unwrap_or(0);
            self.bound.truncate(bound);
        }
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        let outer = self.scope;
        let populated = || self.scopes.statement(self.file, it.span().start);
        self.scope = self.within.or_else(populated);
        walk::walk_statement(self, it);
        // What is left is of no statement inside this one.
        let span = it.span();
        let from = self.thrown.partition_point(|(at, _)| *at < span.start);
        let to = self.thrown.partition_point(|(at, _)| *at < span.end);
        self.throws(from..to);
        self.scope = outer;
    }

    // A signature's own: a declaration's are bound where it is visited.
    fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
        self.bind(Some(it), None);
    }

    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        let decl = self.written(vec![it.id.name.to_string()]);
        let ps = it.type_parameters.as_deref();
        self.block(&decl, ps);
        self.held(Some(decl.clone()), |walk| {
            walk.bind(ps, Some(&decl));
            for parent in &it.extends {
                let path = type_name_path(&parent.type_name);
                if let Some(path) = path.clone() {
                    walk.reference(path, How::Parent(decl.clone()));
                }
                walk.args(path, parent.type_arguments.as_deref());
            }
            walk.visit_ts_interface_body(&it.body);
        });
    }

    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        let decl = self.written(vec![it.id.name.to_string()]);
        let ps = it.type_parameters.as_deref();
        self.block(&decl, ps);
        self.held(Some(decl.clone()), |walk| {
            walk.bind(ps, Some(&decl));
            walk.visit_ts_type(&it.type_annotation);
        });
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        let decl = it
            .id
            .as_ref()
            .map(|id| self.written(vec![id.name.to_string()]));
        let ps = it.type_parameters.as_deref();
        if let Some(decl) = &decl {
            self.block(decl, ps);
        }
        // One with no name is no declaration: an expression's, real.
        self.held(decl.clone(), |walk| {
            walk.bind(ps, decl.as_ref());
            if let Some(parent) = &it.heritage {
                let path = expression_path(&parent.expression);
                match path.clone() {
                    Some(path) => walk.reference(path, How::Value),
                    // `extends mixin<M>()`: what the expression names.
                    None => walk.visit_expression(&parent.expression),
                }
                walk.args(path, parent.type_arguments.as_deref());
            }
            for parent in &it.implements {
                let path = type_name_path(&parent.expression);
                if let Some(path) = path.clone() {
                    walk.reference(path, How::Value);
                }
                walk.args(path, parent.type_arguments.as_deref());
            }
            walk.visit_class_body(&it.body);
        });
    }

    fn visit_ts_construct_signature_declaration(
        &mut self,
        it: &TSConstructSignatureDeclaration<'a>,
    ) {
        let outer = self.bound.len();
        let result = it.return_type.as_ref().map(|r| &r.type_annotation);
        self.bind_constructed(it.type_parameters.as_deref(), result);
        self.visit_formal_parameters(&it.params);
        if let Some(result) = result {
            self.visit_ts_type(result);
        }
        self.bound.truncate(outer);
    }

    fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
        let outer = self.bound.len();
        let result = &it.return_type.type_annotation;
        self.bind_constructed(it.type_parameters.as_deref(), Some(result));
        self.visit_formal_parameters(&it.params);
        self.visit_ts_type(result);
        self.bound.truncate(outer);
    }

    // The parse binds no parameter of a function type's own, so a name
    // of one is what the enclosing scope has it be.
    fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
        for p in it.type_parameters.iter().flat_map(|ps| &ps.params) {
            if let Some(bound) = &p.constraint {
                self.visit_ts_type(bound);
            }
            if let Some(default) = &p.default {
                self.visit_ts_type(default);
            }
        }
        if let Some(this) = &it.this_param {
            self.visit_ts_this_parameter(this);
        }
        self.visit_formal_parameters(&it.params);
        self.visit_ts_type_annotation(&it.return_type);
    }

    // `this` is the interface or the class it is written in, a value.
    fn visit_ts_this_type(&mut self, _: &TSThisType) {
        if let Some(holder) = self.holder.clone() {
            self.push(Named::Decl(holder), How::Value);
        }
    }

    fn visit_ts_type_reference(&mut self, it: &TSTypeReference<'a>) {
        let how = self.how.take().unwrap_or(How::Value);
        let path = type_name_path(&it.type_name);
        if let Some(path) = path.clone() {
            self.reference(path, how);
        }
        self.args(path, it.type_arguments.as_deref());
    }

    fn visit_ts_type_operator(&mut self, it: &TSTypeOperator<'a>) {
        match it.operator {
            TSTypeOperatorOperator::Keyof if !self.mapped_keys => {
                self.read_as(&it.type_annotation, How::KeyOf)
            }
            _ => walk::walk_ts_type_operator(self, it),
        }
    }

    fn visit_ts_indexed_access_type(&mut self, it: &TSIndexedAccessType<'a>) {
        self.read_as(&it.object_type, How::Index);
        self.visit_ts_type(&it.index_type);
    }

    fn visit_ts_mapped_type(&mut self, it: &TSMappedType<'a>) {
        let outer = self.bound.len();
        self.bound.push((it.key.name.to_string(), None));
        // An object of the keys of what it maps over is a value of it:
        // the evaluator reads one with its source's members as the
        // source, through an `Extract`, an `Exclude` and an intersection
        // of the keys too. So a `keyof` anywhere in the keys is a value's.
        let outer_keys = std::mem::replace(&mut self.mapped_keys, true);
        self.visit_ts_type(&it.constraint);
        self.mapped_keys = outer_keys;
        if let Some(name) = &it.name_type {
            self.visit_ts_type(name);
        }
        if let Some(value) = &it.type_annotation {
            self.visit_ts_type(value);
        }
        self.bound.truncate(outer);
    }

    fn visit_ts_conditional_type(&mut self, it: &TSConditionalType<'a>) {
        let outer = self.bound.len();
        self.visit_ts_type(&it.check_type);
        self.visit_ts_type(&it.extends_type);
        self.visit_ts_type(&it.true_type);
        // An `infer` name is bound in the true branch alone.
        self.bound.truncate(outer);
        self.visit_ts_type(&it.false_type);
    }

    fn visit_ts_infer_type(&mut self, it: &TSInferType<'a>) {
        if let Some(bound) = &it.type_parameter.constraint {
            self.visit_ts_type(bound);
        }
        self.bound
            .push((it.type_parameter.name.name.to_string(), None));
    }

    // `import("m").M` names the `M` of a module, which is none the walk
    // resolves: a value of every declaration of the name.
    fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
        let name = match &it.qualifier {
            Some(TSImportTypeQualifier::Identifier(id)) => Some(id.name.to_string()),
            Some(TSImportTypeQualifier::QualifiedName(name)) => Some(name.right.name.to_string()),
            None => None,
        };
        if let Some(name) = name {
            let unresolved = Written {
                scope: None,
                path: vec![name],
            };
            self.push(Named::Decl(unresolved), How::Value);
        }
        self.args(None, it.type_arguments.as_deref());
    }
}

/// What the source reads as a map alone.
#[derive(Clone, Debug, Default)]
pub(crate) struct Maps {
    /// The interfaces: something a root reaches keys or indexes each, and
    /// no reference to it is a value's.
    pub(crate) interfaces: HashSet<TypeId>,
    /// Those of them nothing keys but the lib's map they extend.
    pub(crate) heirs: HashSet<TypeId>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Decl(TypeId),
    Param(TypeId, usize),
}

#[derive(Clone, Copy)]
enum Read {
    Keyed,
    Arg(TypeId, usize),
    Parent(TypeId),
    Value,
}

/// The maps of every file parsed.
///
/// `roots` are the declarations that exist at runtime, with those a
/// value is one of whatever reads them: what is reached is reached from
/// them and from the functions and variables. `heirs` are the interfaces
/// that extend a lib's map, which is all that reads them as one. `shared`
/// are the declarations a lib declares too: what the lib has each read
/// its parameters as is none the walk sees, so none of them is a map's.
pub(crate) fn settle(
    gctx: &GlobalContext,
    roots: &HashSet<TypeId>,
    heirs: &HashSet<TypeId>,
    shared: &HashSet<TypeId>,
) -> Maps {
    let reads = &gctx.reads;
    let mut named: HashMap<String, Vec<TypeId>> = HashMap::new();
    for (id, decl) in gctx.iter_types() {
        if let Some(name) = crate::parse::declaration_name(&decl.kind) {
            named.entry(name).or_default().push(id);
        }
    }
    let resolve = |w: &Written| gctx.resolve_path(w.scope?, &w.path.join("."));
    // What a name the registry doesn't resolve could name: every
    // declaration of it, and of what it is imported or exported as.
    let could_name = |w: &Written| -> Vec<TypeId> {
        let mut names = vec![w.path.last().cloned().unwrap_or_default()];
        let mut i = 0;
        while i < names.len() {
            let aliased = gctx.scopes.aliased(&names[i]);
            let more = aliased.into_iter().filter(|a| !names.contains(a));
            let more: Vec<String> = more.cloned().collect();
            names.extend(more);
            i += 1;
        }
        let ids = names.iter().filter_map(|n| named.get(n)).flatten();
        ids.copied().collect()
    };
    let generic = |id: TypeId| {
        let kind = &gctx.get_type(id).kind;
        matches!(kind, TypeKind::Class(_) | TypeKind::Interface(_))
    };

    let mut params: HashSet<(TypeId, usize)> = HashSet::new();
    for (decl, n) in &reads.blocks {
        let whole = |id: &TypeId| generic(*id) && !shared.contains(id);
        if let Some(id) = resolve(decl).filter(whole) {
            params.extend((0..*n).map(|j| (id, j)));
        }
    }
    // Each reference by what it names, with the declaration it is written
    // in: none for what exists at runtime, or is no declaration the
    // registry has.
    let mut refs: HashMap<Target, Vec<(Read, Option<TypeId>)>> = HashMap::new();
    let mut reached: HashSet<TypeId> = roots.clone();
    let mut names: HashMap<TypeId, Vec<TypeId>> = HashMap::new();
    // The values of a parameter of what is no class or interface: of an
    // alias a construct signature builds its result through.
    let mut through: Vec<(TypeId, Option<TypeId>)> = Vec::new();
    for r in &reads.refs {
        let (decl, at) = match &r.names {
            Named::Decl(w) => (w, None),
            Named::Param(w, j) => (w, Some(*j)),
        };
        let target = |id: TypeId| match at {
            Some(j) => Target::Param(id, j),
            None => Target::Decl(id),
        };
        let holder = r.holder.as_ref().and_then(resolve);
        let mut reach = |id: TypeId| match holder {
            Some(holder) => names.entry(holder).or_default().push(id),
            None => drop(reached.insert(id)),
        };
        let Some(id) = resolve(decl) else {
            for id in could_name(decl) {
                reach(id);
                refs.entry(target(id))
                    .or_default()
                    .push((Read::Value, holder));
            }
            continue;
        };
        reach(id);
        if at.is_some() && !generic(id) {
            if matches!(r.how, How::Value) {
                through.push((id, holder));
            }
            continue;
        }
        let read = match &r.how {
            How::KeyOf | How::Index => Read::Keyed,
            How::Arg(of, j) => resolve(of).map_or(Read::Value, |of| Read::Arg(of, *j)),
            How::Parent(heir) => resolve(heir).map_or(Read::Value, Read::Parent),
            How::Value => Read::Value,
        };
        refs.entry(target(id)).or_default().push((read, holder));
    }
    let mut pending: Vec<TypeId> = reached.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for named in names.get(&id).into_iter().flatten() {
            if reached.insert(*named) {
                pending.push(*named);
            }
        }
    }
    let written_in_reach = |holder: &Option<TypeId>| holder.is_none_or(|h| reached.contains(&h));
    // Which parameter of what the alias names it is, is the lowering's to
    // say: each is a value.
    for (alias, holder) in through {
        let mut seen = HashSet::new();
        let mut pending = vec![alias];
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if !generic(id) {
                pending.extend(names.get(&id).into_iter().flatten());
                continue;
            }
            for p in params.iter().filter(|(of, _)| *of == id) {
                let read = (Read::Value, holder);
                refs.entry(Target::Param(p.0, p.1)).or_default().push(read);
            }
        }
    }

    let candidates: HashSet<TypeId> = gctx
        .iter_types()
        .filter(|(id, decl)| {
            matches!(decl.kind, TypeKind::Interface(_))
                && !roots.contains(id)
                && !gctx.builtin_type_ids.contains(id)
                && !gctx.evaluated_type_ids.contains(id)
        })
        .map(|(id, _)| id)
        .collect();
    let none = Vec::new();
    let of = |t: Target| refs.get(&t).unwrap_or(&none);
    let mut left: HashSet<TypeId> = HashSet::new();
    loop {
        // The greatest sets with no value's reference.
        let mut maps: HashSet<TypeId> = candidates.difference(&left).copied().collect();
        let mut map_only = params.clone();
        loop {
            let type_only = |(r, _): &(Read, Option<TypeId>)| match r {
                Read::Keyed => true,
                Read::Arg(of, j) => map_only.contains(&(*of, *j)),
                Read::Parent(heir) => maps.contains(heir),
                Read::Value => false,
            };
            let valued_params: Vec<(TypeId, usize)> = map_only
                .iter()
                .filter(|(id, j)| !of(Target::Param(*id, *j)).iter().all(type_only))
                .copied()
                .collect();
            let valued: Vec<TypeId> = maps
                .iter()
                .filter(|id| !of(Target::Decl(**id)).iter().all(type_only))
                .copied()
                .collect();
            if valued_params.is_empty() && valued.is_empty() {
                break;
            }
            for p in valued_params {
                map_only.remove(&p);
            }
            for id in valued {
                maps.remove(&id);
            }
        }
        let read_by_keys = keys(&maps, &map_only, &HashSet::new(), &of, &written_in_reach);
        let read = keys(&maps, &map_only, heirs, &of, &written_in_reach);
        // One nothing keys is whole, and so a value where it is an heir.
        let unread: Vec<TypeId> = maps.difference(&read).copied().collect();
        if unread.is_empty() {
            return Maps {
                heirs: maps.difference(&read_by_keys).copied().collect(),
                interfaces: maps,
            };
        }
        left.extend(unread);
    }
}

/// Those of `maps` that something reached keys or indexes: itself, a
/// parameter it is given at, or an heir. Each of `heirs` is read so by
/// what it extends.
fn keys<'r>(
    maps: &HashSet<TypeId>,
    map_only: &HashSet<(TypeId, usize)>,
    heirs: &HashSet<TypeId>,
    of: &impl Fn(Target) -> &'r Vec<(Read, Option<TypeId>)>,
    written_in_reach: &impl Fn(&Option<TypeId>) -> bool,
) -> HashSet<TypeId> {
    let mut keyed_params: HashSet<(TypeId, usize)> = HashSet::new();
    let mut keyed: HashSet<TypeId> = maps.intersection(heirs).copied().collect();
    loop {
        let reads_keys = |(r, holder): &(Read, Option<TypeId>)| match r {
            Read::Keyed => written_in_reach(holder),
            Read::Arg(of, j) => keyed_params.contains(&(*of, *j)) && written_in_reach(holder),
            Read::Parent(heir) => keyed.contains(heir),
            Read::Value => false,
        };
        let more_params: Vec<(TypeId, usize)> = map_only
            .iter()
            .filter(|p| !keyed_params.contains(*p))
            .filter(|(id, j)| of(Target::Param(*id, *j)).iter().any(reads_keys))
            .copied()
            .collect();
        let more: Vec<TypeId> = maps
            .iter()
            .filter(|id| !keyed.contains(*id))
            .filter(|id| of(Target::Decl(**id)).iter().any(reads_keys))
            .copied()
            .collect();
        if more_params.is_empty() && more.is_empty() {
            return keyed;
        }
        keyed_params.extend(more_params);
        keyed.extend(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The maps of `src`, with its classes what exists at runtime.
    fn maps(src: &str) -> Vec<String> {
        let (_, gctx) = crate::parse::parse_single_source(src, None).unwrap();
        let classes = gctx
            .iter_types()
            .filter(|(_, d)| matches!(d.kind, TypeKind::Class(_)));
        let roots: HashSet<TypeId> = classes.map(|(id, _)| id).collect();
        let maps = settle(&gctx, &roots, &HashSet::new(), &HashSet::new());
        let name = |id: &TypeId| crate::parse::declaration_name(&gctx.get_type(*id).kind);
        let mut names: Vec<String> = maps.interfaces.iter().filter_map(name).collect();
        names.sort();
        names
    }

    const M: &str = "interface E { type: string }
        interface M { a: E; b: E }
        declare function key<K extends keyof M>(k: K): M[K];";

    fn whole(rest: &str) -> bool {
        !maps(&format!("{M}\n{rest}")).contains(&"M".to_string())
    }

    #[test]
    fn what_a_member_throws_is_a_value() {
        assert!(whole("declare class C { /** @throws {M} */ m(): void; }"));
        assert!(whole(
            "/** @throws {RangeError | M} when it does */ declare function f(): void;"
        ));
        assert!(whole(
            "declare namespace N { interface I { /** @throws {M} */ p: string } }"
        ));
        assert!(!whole(
            "declare class C { /** Throws no {M}. */ m(): void; }"
        ));
    }

    #[test]
    fn a_reference_is_a_values_unless_it_keys_or_indexes() {
        assert_eq!(maps(M), ["M"]);
        for value in [
            "declare function f(m: M): void;",
            "declare function f(): M | null;",
            "declare function f(m: Partial<M>): void;",
            "declare function f(m: Pick<M, \"a\">): void;",
            "declare function f(m: M[]): void;",
            "declare function f<T extends M>(t: T): void;",
            "declare function f(this: M): void;",
            "declare function f(x: unknown): x is M;",
            "declare function f(x: M extends object ? string : number): void;",
            "declare function f(x: new () => M): void;",
            "declare function f(x: { [K in keyof M]: M[K] }): void;",
            "declare function f(x: import(\"m\").M): void;",
            "declare class C implements M { a: E; b: E }",
            "declare class C { [Symbol.iterator](): Iterator<M>; }",
            "type N = M; declare function f(): N;",
            "interface Sub extends M { c: E } declare function f(): Sub;",
        ] {
            assert!(whole(value), "{value}");
        }
        for map in [
            "declare function f(k: keyof M): void;",
            "declare function f(v: M[\"a\"]): void;",
            "declare function f(x: { [K in \"a\" | \"b\"]: M[K] }): void;",
            "interface Sub extends M { c: E } declare function f<K extends keyof Sub>(k: K): void;",
            "declare namespace Other { interface M { x: number } function f(m: M): void; }",
            "declare class Box<M> { m(x: M): void; }",
            "declare function f<M>(x: M): void;",
        ] {
            assert!(!whole(map), "{map}");
        }
    }

    const STORE: &str = "interface Settings { depth: number; label: string }
        declare const settings: Store<Settings>;";

    fn store(members: &str) -> Vec<String> {
        let store = format!(
            "declare class Store<T extends Record<string, unknown>> {{
               get<K extends keyof T>(key: K): T[K];
               {members}
             }}"
        );
        maps(&format!("{STORE}\n{store}"))
    }

    #[test]
    fn an_argument_is_read_as_its_parameter_is() {
        assert_eq!(store(""), ["Settings"]);
        for map in [
            "chain(): Store<T>;",
            "watch<K extends keyof T>(name: K, cb: (value: T[K]) => void): void;",
            "keys(): (keyof T)[];",
        ] {
            assert_eq!(store(map), ["Settings"], "{map}");
        }
        for value in [
            "getState(): T;",
            "set(next: T | ((prev: T) => T)): void;",
            "is(x: unknown): x is T;",
            "run(this: T): void;",
            "all(): Partial<T>;",
            "errors: { [K in keyof T]?: string };",
            "sub<U extends T>(): Store<U>;",
            "maybe(): Store<T | undefined>;",
            "pick<U>(sel: (state: T) => U): U;",
        ] {
            assert!(store(value).is_empty(), "{value}");
        }
    }

    #[test]
    fn a_parameter_passed_on_is_read_as_what_takes_it() {
        let keyed = "interface Keyed<X> { at<K extends keyof X>(key: K): X[K] }";
        assert_eq!(
            store(&format!("keyed: Keyed<T>; }} {keyed} interface Z {{")),
            ["Settings"]
        );
        let held = "interface Held<X> { value: X }";
        assert!(store(&format!("held: Held<T>; }} {held} interface Z {{")).is_empty());
        // Round a cycle nothing but a key reads it.
        let peer = "interface Peer<X> { store: Store<X>; at<K extends keyof X>(key: K): void }";
        assert_eq!(
            store(&format!("peer: Peer<T>; }} {peer} interface Z {{")),
            ["Settings"]
        );
        // An alias that is no object is read as none of its parameters.
        let alias = "type Opt<X> = Store<X> | undefined;";
        assert!(maps(&format!(
            "{STORE}\n{alias}\ndeclare const o: Opt<Settings>;
            declare class Store<T> {{ get<K extends keyof T>(key: K): T[K]; }}"
        ))
        .is_empty());
    }

    #[test]
    fn a_default_is_the_argument_where_none_is_written() {
        let src = "interface Settings { depth: number }
            declare class Store<T = Settings> { get<K extends keyof T>(key: K): T[K]; }
            declare const s: Store;";
        assert_eq!(maps(src), ["Settings"]);
        let src = "interface Settings { depth: number }
            declare class Store<T = Settings> { get<K extends keyof T>(key: K): T[K]; all(): T; }
            declare const s: Store;";
        assert!(maps(src).is_empty());
    }

    #[test]
    fn a_signatures_own_parameter_is_a_value_and_so_is_its_bound() {
        for own in [
            "declare function create<S extends Settings>(init: S | (() => S)): Store<S>;",
            "declare function is<S extends Settings>(store: Store<S>, x: unknown): x is S;",
            "declare function create<S extends Settings>(): Store<S>;",
        ] {
            let src = format!(
                "interface Settings {{ depth: number }}
                 declare class Store<T> {{ get<K extends keyof T>(key: K): T[K]; }}
                 {own}"
            );
            assert!(maps(&src).is_empty(), "{own}");
        }
    }

    #[test]
    fn every_block_of_a_declaration_is_the_declaration() {
        let keyed = "get<K extends keyof T>(key: K): T[K];";
        for (merged, map) in [
            (
                format!("interface Store<T> {{ {keyed} }} interface Store<T> {{ all(): T }}"),
                false,
            ),
            (
                format!("interface Store<T> {{ {keyed} }} interface Store<U> {{ all(): U }}"),
                false,
            ),
            (
                format!("interface Store<T> {{ {keyed} }} interface Store<U> {{ size: number }}"),
                true,
            ),
            (
                format!("declare class Store<T> {{ {keyed} }} interface Store<T> {{ all(): T }}"),
                false,
            ),
            (
                format!("type Store<T> = {{ {keyed} is(x: unknown): x is T }};"),
                false,
            ),
            (format!("type Store<T> = {{ {keyed} }};"), true),
            (
                format!(
                    "declare namespace lib {{ interface Store<T> {{ {keyed} }} }}
                     declare namespace lib {{ interface Store<T> {{ all(): T }} }}
                     import Store = lib.Store;"
                ),
                false,
            ),
            (
                format!(
                    "interface Store<T> {{ {keyed} }}
                     declare global {{ interface Store<T> {{ all(): T }} }}
                     export {{}};"
                ),
                false,
            ),
        ] {
            let src = format!("{STORE}\n{merged}");
            assert_eq!(maps(&src) == ["Settings"], map, "{merged}");
        }
    }

    #[test]
    fn a_vars_constructor_is_its_classs() {
        let iface = "interface Emitter<T> { on<K extends keyof T>(type: K): void }
            interface SockMap { open: string }
            declare class Sock { m(this: Emitter<SockMap>): void }";
        for (var, map) in [
            (
                "declare var Emitter: { new <T>(): Emitter<T>; prototype: Emitter<any> };",
                true,
            ),
            (
                "declare var Emitter: { new <T>(x: T): Emitter<T>; prototype: Emitter<any> };",
                false,
            ),
            ("declare var Emitter: { new <U>(x: U): Emitter<U> };", false),
            (
                "interface EmitterConstructor { new <U>(x: U): Emitter<U> }
                 declare var Emitter: EmitterConstructor;",
                false,
            ),
            // A static's own parameter is no parameter of the class.
            (
                "declare var Emitter: { new <T>(): Emitter<T>; of<V>(v: V): Emitter<V> };",
                true,
            ),
        ] {
            let src = format!("{iface}\n{var}");
            assert_eq!(maps(&src) == ["SockMap"], map, "{var}");
        }
    }

    #[test]
    fn an_abstract_classs_constructor_takes_a_value() {
        let src = "interface Settings { depth: number }
            declare abstract class Store<T> {
              constructor(init: T);
              get<K extends keyof T>(key: K): T[K];
            }
            declare class App extends Store<Settings> {}";
        assert!(maps(src).is_empty());
    }

    #[test]
    fn a_map_nothing_real_reaches_is_whole() {
        let doc = "interface TagMap { a: string }
            interface Doc { create<K extends keyof TagMap>(tag: K): TagMap[K] }";
        assert!(maps(doc).is_empty());
        assert_eq!(maps(&format!("{doc}\ndeclare const doc: Doc;")), ["TagMap"]);
        // Through what a root names, however far.
        let far = "interface Page { doc: Doc } declare function page(): Page;";
        assert_eq!(maps(&format!("{doc}\n{far}")), ["TagMap"]);
        // An heir nothing keys is whole, and its parent a value of it.
        let heir = "interface More extends TagMap { b: string } declare const doc: Doc;";
        assert!(maps(&format!("{doc}\n{heir}")).is_empty());
    }

    #[test]
    fn a_name_the_registry_resolves_is_the_declaration_it_resolves_to() {
        // A renamed import and an alias of a namespace's member are what
        // they name.
        let src = "declare namespace lib { interface M { a: string } }
            import N = lib.M;
            declare function key<K extends keyof lib.M>(k: K): void;";
        assert_eq!(maps(src), ["M"]);
        assert!(maps(&format!("{src}\ndeclare function f(n: N): void;")).is_empty());
        let module = "declare module \"m\" {
              interface M { a: string }
              export function key<K extends keyof M>(k: K): void;
            }";
        assert_eq!(maps(module), ["M"]);
        let augmented = "declare module \"m\" { export function take(m: M): void; }";
        assert!(maps(&format!("{module}\n{augmented}")).is_empty());
    }

    #[test]
    fn the_keys_of_a_mapped_type_are_a_value_of_what_they_key() {
        for value in [
            "declare function f(): { [K in Extract<keyof M, string>]: M[K] };",
            "declare function f(): { [K in Exclude<keyof M, never>]: M[K] };",
            "declare function f(x: { [K in keyof M & string]: M[K] }): void;",
            "declare function f(): { [K in Extract<Exclude<keyof M, never>, string>]: M[K] };",
        ] {
            assert!(whole(value), "{value}");
        }
        assert_eq!(store(""), ["Settings"]);
        for all in [
            "{ [K in Extract<keyof T, string>]: T[K] }",
            "{ [K in keyof T & string]: T[K] }",
        ] {
            assert!(store(&format!("all(): {all};")).is_empty(), "{all}");
        }
    }

    #[test]
    fn an_infer_name_is_bound_in_the_true_branch_alone() {
        let un = |branches: &str| {
            format!("type Un<T> = T extends Promise<infer M> ? {branches}; declare function f(): Un<string>;")
        };
        assert!(whole(&un("never : M")));
        assert!(!whole(&un("M : never")));
        assert!(store("rest(): string extends Array<infer T> ? never : T;").is_empty());
        assert_eq!(
            store("rest(): string extends Array<infer T> ? T : never;"),
            ["Settings"]
        );
    }

    #[test]
    fn a_function_types_own_parameter_is_the_enclosing_name() {
        assert!(whole("declare function f(cb: <M>(x: M) => void): void;"));
        assert!(store("map: <T>(x: T) => T;").is_empty());
    }

    #[test]
    fn this_is_a_value_of_what_it_is_written_in() {
        for member in ["self: this", "all: this[]", "each: (x: this) => void"] {
            let src = format!(
                "interface M {{ a: string; {member} }}
                 declare function key<K extends keyof M>(k: K): M[K];"
            );
            assert!(maps(&src).is_empty(), "{member}");
        }
    }

    #[test]
    fn what_a_classs_parent_expression_names_is_a_value() {
        assert!(whole(
            "declare function mixin<T>(): new () => object;
             declare class C extends mixin<M>() {}"
        ));
    }

    #[test]
    fn a_constructors_own_parameter_is_its_results_however_it_is_written() {
        let iface = "interface Emitter<T> { on<K extends keyof T>(type: K): void }
            interface SockMap { open: string }
            declare class Sock { m(this: Emitter<SockMap>): void }";
        for (var, map) in [
            ("declare var Emitter: new <T>(x: T) => Emitter<T>;", false),
            ("declare var Emitter: new <T>() => Emitter<T>;", true),
            (
                "declare var Emitter: { new <A, T>(a: A, x: T): Emitter<T> };",
                false,
            ),
            (
                "type Made<T> = Emitter<T>;
                 declare var Emitter: { new <T>(x: T): Made<T> };",
                false,
            ),
            (
                "type Made<T> = Emitter<T>;
                 declare var Emitter: { new <T>(): Made<T> };",
                true,
            ),
        ] {
            let src = format!("{iface}\n{var}");
            assert_eq!(maps(&src) == ["SockMap"], map, "{var}");
        }
        let qualified = |params: &str| {
            format!(
                "declare namespace lib {{
                   interface Em<T> {{ on<K extends keyof T>(type: K): void }}
                   var Em: {{ new <T>({params}): lib.Em<T> }};
                 }}
                 interface SockMap {{ open: string }}
                 declare class Sock {{ m(this: lib.Em<SockMap>): void }}"
            )
        };
        assert_eq!(maps(&qualified("")), ["SockMap"]);
        assert!(maps(&qualified("x: T")).is_empty());
    }
}
