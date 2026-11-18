use std::collections::BTreeMap;

use crate::scan::model::*;
use crate::utils::syntax::class_of_qualname;
use crate::utils::text;
use crate::card::CardId;
use super::super::builder::Builder;
use super::super::types::*;


const MAX_CANDIDATES: usize = 8;

pub(crate) fn import_label(imp: &ImportInfo) -> String {
    let suffix = if imp.alias {
        format!(" as {}", imp.local)
    } else {
        String::new()
    };
    if imp.module_import {
        format!("import {}{}", imp.module, suffix)
    } else {
        format!("from {} import {}{}", imp.module, imp.orig, suffix)
    }
}

#[derive(Default)]

pub(crate) struct Resolution {
    pub chosen: Option<String>,
    pub conf: Confidence,
    pub candidates: Vec<String>,
    pub imported: Option<String>,
    pub typed: Option<String>,
}

pub(crate) struct Caller<'a> {
    pub(crate) from: &'a str,
    pub(crate) module: String,
    pub(crate) qualname: Option<String>,
}

impl<'a> Caller<'a> {
    pub(crate) fn new(from: &'a str, cards: &BTreeMap<String, Card>) -> Self {
        Self {
            from,
            module: CardId::module_of(from).unwrap_or("").to_string(),
            qualname: cards.get(from).map(|c| c.qualname.clone()),
        }
    }
}

pub(crate) fn bind_args(
    cards: &BTreeMap<String, Card>,
    raw: &RawCall,
    to: &str,
) -> BTreeMap<String, String> {
    let mut args = BTreeMap::new();
    let Some(target_card) = cards.get(to) else {
        return args;
    };
    for (i, expr) in raw.pos.iter().enumerate() {
        if let Some(p) = target_card.params.get(i) {
            args.insert(p.clone(), expr.clone());
        }
    }
    for (k, v) in &raw.kwargs {
        if target_card.params.contains(k) {
            args.insert(k.clone(), v.clone());
        }
    }
    args
}

pub(crate) struct Resolver<'a> {
    pub(crate) b: &'a Builder,
    pub(crate) by_name: &'a BTreeMap<String, Vec<String>>,
    pub(crate) card_locals: &'a BTreeMap<String, BTreeMap<String, String>>,
    pub(crate) class_attrs: &'a BTreeMap<String, BTreeMap<String, String>>,
}

impl Resolver<'_> {
    pub(crate) fn resolve(&self, raw: &RawCall, caller: &Caller) -> Resolution {
        if super::super::types::BUILTINS.contains(&raw.target.as_str()) {
            return Resolution {
                conf: Confidence::Builtin,
                ..Default::default()
            };
        }
        match raw.kind {
            CallKind::SelfRef => self.self_ref(raw, caller),
            CallKind::SelfAttr => self.self_attr(raw, caller),
            CallKind::Attr => self.attr(raw, caller),
            CallKind::Name => self.name(raw, caller),
            CallKind::Other => Resolution::default(),
        }
    }

    pub(crate) fn self_ref(&self, raw: &RawCall, caller: &Caller) -> Resolution {
        let mut r = Resolution::default();
        let Some(qualname) = &caller.qualname else {
            return r;
        };
        let Some(cls) = class_of_qualname(qualname) else {
            return r;
        };
        let Some(mid) = self
            .b
            .graph
            .methods
            .get(&(caller.module.clone(), cls))
            .and_then(|m| m.get(&raw.target))
        else {
            return r;
        };
        r.chosen = Some(mid.clone());
        // `self.m()` 只在自己的类里确定。同模块里另一个类也叫这个名字不算候选，
        // 除非它是本类的子类并覆盖了它——那才是真的多重分派。
        let overrides = self.subclass_overrides(mid, &raw.target);
        if overrides.is_empty() {
            r.conf = Confidence::Exact;
        } else {
            r.conf = Confidence::Poly;
            r.candidates = overrides.into_iter().take(MAX_CANDIDATES).collect();
        }
        r
    }

    /// 找出继承自 `mid` 所在类、并且自己定义了同名方法的那些（只看这一批已解析的
    /// 类图；图里没有就当作没有覆盖，宁可少报候选，不要拿同模块的兄弟类充数）。
    pub(crate) fn subclass_overrides(&self, mid: &str, name: &str) -> Vec<String> {
        let Some(base_cls) = CardId::parse(mid) else {
            return Vec::new();
        };
        let base_short = base_cls.qualname();
        let mut out = Vec::new();
        for (id, (_module, bases)) in &self.b.graph.class_bases {
            if id == &base_cls.clone().into_string() {
                continue;
            }
            let inherits = bases
                .iter()
                .any(|b| b.rsplit('.').next().unwrap_or(b) == base_short);
            if !inherits {
                continue;
            }
            let Some(cid) = CardId::parse(id) else {
                continue;
            };
            if let Some(found) = self
                .b
                .graph
                .methods
                .get(&(cid.module().to_string(), cid.qualname().to_string()))
                .and_then(|m| m.get(name))
            {
                out.push(found.clone());
            }
        }
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn self_attr(&self, raw: &RawCall, caller: &Caller) -> Resolution {
        let mut r = Resolution::default();
        let (Some(qualname), Some(attr)) = (&caller.qualname, &raw.recv) else {
            return r;
        };
        let Some(cls) = class_of_qualname(qualname) else {
            return r;
        };
        let Some(cls_id) = self
            .b
            .graph
            .class_ids
            .get(&(caller.module.clone(), cls))
            .cloned()
        else {
            return r;
        };
        let Some(attr_cls) = self
            .class_attrs
            .get(&cls_id)
            .and_then(|a| a.get(attr))
            .cloned()
        else {
            return r;
        };
        let Some(mid) = self.b.find_method(&attr_cls, &raw.target, 0) else {
            return r;
        };
        r.chosen = Some(mid);
        r.conf = Confidence::Exact;
        r.typed = Some(format!("{attr}: {}", text::short_name(&attr_cls)));
        r
    }

    /// 没导入的名字只可能来自本文件的某个作用域：先看调用点所在卡片自己（同函数内
    /// 定义的嵌套函数），再一层层往外，最后才是模块级。不跨文件——那是运行时
    /// NameError，猜别的模块里的同名函数只会造出假边。
    ///
    /// 不按定义行号过滤：函数体是延迟执行的，`def a(): return b()` 写在 `def b()`
    /// 前面照样能跑；行号顺序只有在模块顶层代码里才成立，那种写法几乎没有。
    pub(crate) fn scope_lookup(&self, caller: &Caller, name: &str) -> Option<String> {
        let mut scope = caller.qualname.as_deref().unwrap_or("");
        if scope == crate::card::MODULE_ENTRY_QUALNAME {
            scope = "";
        }
        loop {
            let qualname = if scope.is_empty() {
                name.to_string()
            } else {
                format!("{scope}.{name}")
            };
            let id = Graph::card_id(&caller.module, &qualname);
            if self.b.card_known(&id, name, self.by_name) {
                return Some(id);
            }
            match scope.rfind('.') {
                Some(i) => scope = &scope[..i],
                None if !scope.is_empty() => scope = "",
                None => return None,
            }
        }
    }

    pub(crate) fn name(&self, raw: &RawCall, caller: &Caller) -> Resolution {
        let mut r = Resolution::default();
        let same = Graph::card_id(&caller.module, &raw.target);
        let mut label_from_import = None;
        if self.b.graph.cards.contains_key(&same) {
            r.chosen = Some(same);
            r.conf = Confidence::Exact;
        } else if let Some(imp) = self.b.import_of(caller.from, &caller.module, &raw.target) {
            let target_id = Graph::card_id(&imp.module, &imp.orig);
            // 查的是目标自己的名字：`from cli import main as cli_main` 里叫 main，
            // 拿本地别名 cli_main 去找是找不到的
            if self.b.card_known(&target_id, &imp.orig, self.by_name) {
                r.chosen = Some(target_id);
                r.conf = Confidence::Exact;
            }
            label_from_import = Some(import_label(imp));
        }
        if r.chosen.is_none() {
            if let Some(hit) = self.scope_lookup(caller, &raw.target) {
                r.chosen = Some(hit);
                r.conf = Confidence::Exact;
            }
        }
        if r.imported.is_none() {
            r.imported = label_from_import;
        }
        r
    }
}

