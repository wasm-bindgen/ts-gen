//! Lowering makes a declaration up as it reads a type: the enum of a union
//! no alias names, the stub of a lib type. The IR may then not write what
//! was read: a type parameter's union bound is dropped, an overload is
//! replaced by another, a lib's declaration takes fewer arguments. So once
//! the IR is whole, a made-up declaration stays only where a member names
//! it, or a declaration that stays does.
//!
//! Two types name a declaration without writing its path. An index `M[K]`
//! reads, erased, as the enum of `M`'s values (IR.md §13), which is why
//! lowering declares it. A `buffer` is `ArrayBuffer` or `ArrayBufferView`,
//! the classes its derived variants take (§7).

use std::collections::{HashMap, HashSet};

use ts_gen_abi::ir as abi;
use ts_gen_abi::keyed;
use ts_gen_abi::resolve::{libs_for, Context, Location, Symbols, Target};
use ts_gen_abi::union::BUFFER_HANDLES;

/// Drops each of `made_up` that nothing of `ir` names. The source's own
/// declarations stay, named or not. A path resolves as a reader of `ir`
/// has it, against the libs `ir` is with, of those `supplied`.
pub(super) fn sweep(ir: &mut abi::Ir, supplied: &[abi::Ir], made_up: &HashSet<Location>) {
    if made_up.is_empty() {
        return;
    }
    let (mut held, by) = {
        let libs = libs_for(ir, supplied).unwrap_or_default();
        let mut names = Names {
            symbols: &Symbols::with_libs(ir, &libs),
            made_up,
            named: HashSet::new(),
            by: HashMap::new(),
        };
        names.items(&ir.items, &Context::default());
        (names.named, names.by)
    };
    let mut todo: Vec<Location> = held.iter().cloned().collect();
    while let Some(at) = todo.pop() {
        for next in by.get(&at).into_iter().flatten() {
            if held.insert(next.clone()) {
                todo.push(next.clone());
            }
        }
    }
    let gone: HashSet<&Location> = made_up.iter().filter(|at| !held.contains(at)).collect();
    if !gone.is_empty() {
        retain(&mut ir.items, None, &mut Vec::new(), &gone);
    }
}

fn retain(
    items: &mut Vec<abi::Decl>,
    module: Option<&str>,
    ns: &mut Vec<String>,
    gone: &HashSet<&Location>,
) {
    items.retain_mut(|d| {
        let name = match d {
            abi::Decl::Namespace(n) => {
                let had = n.items.len();
                ns.push(n.name.clone());
                retain(&mut n.items, module, ns, gone);
                ns.pop();
                // A namespace is declared for what it holds.
                return !n.items.is_empty() || had == 0;
            }
            abi::Decl::Module(m) => {
                retain(&mut m.items, Some(&m.spec), &mut Vec::new(), gone);
                return true;
            }
            abi::Decl::Member(_) => return true,
            abi::Decl::Class(c) => &c.name,
            abi::Decl::Enum(e) => &e.name,
            abi::Decl::Alias(a) => &a.name,
        };
        let mut path = ns.clone();
        path.push(name.clone());
        !gone.contains(&Location {
            module: module.map(str::to_string),
            path,
        })
    });
}

/// What the IR names: by a member or a declaration of the source's, and by
/// each made-up declaration.
struct Names<'a> {
    symbols: &'a Symbols<'a>,
    made_up: &'a HashSet<Location>,
    /// What is named where the walk is: by the made-up declaration being
    /// read, or else by what stays.
    named: HashSet<Location>,
    by: HashMap<Location, HashSet<Location>>,
}

impl Names<'_> {
    fn path(&mut self, path: &abi::Path, cx: &Context<'_>) {
        if let Some(Target::Decl(at, _)) = self.symbols.resolve(path, cx) {
            self.named.insert(at.clone());
        }
    }

    fn ty(&mut self, t: &abi::Type, cx: &Context<'_>) {
        let mut index = false;
        t.walk(&mut |t| match t {
            abi::Type::Named(r) => self.path(&r.path, cx),
            abi::Type::Future(_, e) => self.path(e, cx),
            abi::Type::Fn(f) => f.throws.iter().for_each(|e| self.path(e, cx)),
            abi::Type::Buffer => {
                for class in BUFFER_HANDLES {
                    self.path(&abi::Path::rooted([class]), cx);
                }
            }
            abi::Type::Index(..) => index = true,
            _ => {}
        });
        if index {
            let erased = keyed::erased(self.symbols, t, cx);
            erased.walk(&mut |t| {
                if let abi::Type::Named(r) = t {
                    self.path(&r.path, cx);
                }
            });
        }
    }

    fn tparams(&mut self, ps: &[abi::TypeParam], cx: &Context<'_>) {
        for p in ps {
            match &p.bound {
                Some(abi::Bound::Subtype(t) | abi::Bound::KeyOf(t)) => self.ty(t, cx),
                Some(abi::Bound::In(ts)) => ts.iter().for_each(|t| self.ty(t, cx)),
                None => {}
            }
            p.default.iter().for_each(|t| self.ty(t, cx));
        }
    }

    /// A template's path runs through IR members from a class, which any
    /// of its prefixes may name.
    fn expr(&mut self, e: &abi::Expr, cx: &Context<'_>) {
        match e {
            abi::Expr::Lit(_) => {}
            abi::Expr::Ref { path, call } => {
                for n in 1..=path.len() {
                    self.path(&abi::Path::new(path[..n].iter().cloned()), cx);
                }
                call.iter().flatten().for_each(|e| self.expr(e, cx));
            }
            abi::Expr::Array(es) => es.iter().for_each(|e| self.expr(e, cx)),
        }
    }

    fn meta(&mut self, meta: &abi::Meta, cx: &Context<'_>) {
        for entry in &meta.attrs.js {
            match entry {
                abi::JsEntry::Instance(preds) => preds
                    .iter()
                    .filter_map(|p| p.of.as_ref())
                    .for_each(|p| self.path(p, cx)),
                abi::JsEntry::Args(ts) | abi::JsEntry::Super(ts) => {
                    for t in ts {
                        match t {
                            abi::Telem::Fill { fields, .. } => {
                                fields.iter().for_each(|(_, e)| self.expr(e, cx))
                            }
                            abi::Telem::Expr(e) => self.expr(e, cx),
                            _ => {}
                        }
                    }
                }
                abi::JsEntry::Let(_, e) | abi::JsEntry::Cancel(e) => self.expr(e, cx),
                _ => {}
            }
        }
    }

    fn member(&mut self, m: &abi::Member, cx: &Context<'_>) {
        let cx = cx.with_tparams(&m.tparams);
        self.tparams(&m.tparams, &cx);
        self.meta(&m.meta, &cx);
        m.params.iter().for_each(|p| self.ty(&p.ty, &cx));
        self.ty(&m.result, &cx);
        m.throws.iter().for_each(|e| self.path(e, &cx));
    }

    fn items(&mut self, items: &[abi::Decl], cx: &Context<'_>) {
        for d in items {
            let name = match d {
                abi::Decl::Namespace(n) => {
                    let mut cx = cx.clone();
                    cx.namespace.push(&n.name);
                    self.items(&n.items, &cx);
                    continue;
                }
                abi::Decl::Module(m) => {
                    let cx = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.items(&m.items, &cx);
                    continue;
                }
                abi::Decl::Member(m) => {
                    self.member(m, cx);
                    continue;
                }
                abi::Decl::Class(c) => &c.name,
                abi::Decl::Enum(e) => &e.name,
                abi::Decl::Alias(a) => &a.name,
            };
            let mut path: Vec<String> = cx.namespace.iter().map(|n| n.to_string()).collect();
            path.push(name.clone());
            let at = Location {
                module: cx.module.map(str::to_string),
                path,
            };
            let made_up = self.made_up.contains(&at);
            let outer = match made_up {
                true => std::mem::take(&mut self.named),
                false => HashSet::new(),
            };
            match d {
                abi::Decl::Class(c) => {
                    let cx = cx.with_class(c);
                    self.meta(&c.meta, &cx);
                    self.tparams(&c.tparams, &cx);
                    for parent in &c.extends {
                        self.path(&parent.path, &cx);
                        parent.args.iter().for_each(|t| self.ty(t, &cx));
                    }
                    for (key, row) in c.assoc.iter().flat_map(|a| &a.rows) {
                        self.ty(key, &cx);
                        self.ty(row, &cx);
                    }
                    c.members.iter().for_each(|m| self.member(m, &cx));
                }
                abi::Decl::Enum(e) => {
                    e.extends.iter().for_each(|p| self.path(p, cx));
                    for arm in &e.arms {
                        self.meta(&arm.meta, cx);
                        arm.payload.iter().for_each(|t| self.ty(t, cx));
                    }
                    e.members.iter().for_each(|m| self.member(m, cx));
                }
                abi::Decl::Alias(a) => {
                    let cx = cx.with_tparams(&a.tparams);
                    self.tparams(&a.tparams, &cx);
                    self.ty(&a.ty, &cx);
                }
                _ => {}
            }
            if made_up {
                let own = std::mem::replace(&mut self.named, outer);
                self.by.insert(at, own);
            }
        }
    }
}
