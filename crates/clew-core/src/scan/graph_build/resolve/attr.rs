use crate::scan::model::*;
use crate::utils::text;

use super::super::types::*;
use super::kinds::{import_label, Caller, Resolution, Resolver};

impl Resolver<'_> {
    pub(crate) fn attr(&self, raw: &RawCall, caller: &Caller) -> Resolution {
        let mut r = Resolution::default();
        self.attr_from_locals(raw, caller, &mut r);
        if r.chosen.is_none() {
            self.attr_from_import(raw, caller, &mut r);
        }
        if r.chosen.is_none() {
            self.attr_from_ctor(raw, caller, &mut r);
        }
        if r.chosen.is_none() {
            self.attr_external(raw, caller, &mut r);
        }
        r
    }

    /// 这个模块卡片在项目里吗：模块卡的 qualname 统一是 `<module>`，
    /// 按需物化时别的文件还没进 `graph.cards`，所以再查一次全项目的名字表。
    pub(crate) fn is_project_module(&self, module: &str) -> bool {
        let id = Graph::card_id(module, crate::card::MODULE_ENTRY_QUALNAME);
        if self.b.graph.cards.contains_key(&id) {
            return true;
        }
        self.by_name
            .get(crate::card::MODULE_ENTRY_QUALNAME)
            .map_or(false, |ids| ids.iter().any(|x| x == &id))
    }

    /// 接收者链的根源是项目外的模块时提前收口。后面那步按方法名兜底只会在项目里
    /// 找同名的巧合：`os.environ.setdefault()` 的目标在 CPython 的 dict 上，
    /// 兜底却会挂到项目里任意一个叫 `setdefault` 的方法，还是「多态」色。
    pub(crate) fn attr_external(&self, raw: &RawCall, caller: &Caller, r: &mut Resolution) -> bool {
        let Some(recv) = &raw.recv else {
            return false;
        };
        let root = recv.split('.').next().unwrap_or(recv.as_str());
        let Some(imp) = self.b.import_of(caller.from, &caller.module, root) else {
            return false;
        };
        if self.is_project_module(&imp.module) {
            return false;
        }
        r.typed = Some(format!("外部（{recv}）"));
        r.imported = Some(import_label(imp));
        true
    }

    pub(crate) fn attr_from_locals(&self, raw: &RawCall, caller: &Caller, r: &mut Resolution) {
        let Some(recv) = &raw.recv else {
            return;
        };
        let Some(target_cls) = self
            .card_locals
            .get(caller.from)
            .and_then(|m| m.get(recv))
            .cloned()
        else {
            return;
        };
        let Some(mid) = self.b.find_method(&target_cls, &raw.target, 0) else {
            return;
        };
        r.chosen = Some(mid);
        r.conf = Confidence::Exact;
        r.typed = Some(format!("{recv}: {}", text::short_name(&target_cls)));
    }

    pub(crate) fn attr_from_import(&self, raw: &RawCall, caller: &Caller, r: &mut Resolution) {
        let Some(recv) = &raw.recv else {
            return;
        };
        let Some(imp) = self.b.import_of(caller.from, &caller.module, recv).cloned() else {
            return;
        };
        let owners: Vec<String> = if imp.module_import {
            vec![imp.module.clone()]
        } else {
            vec![
                format!("{}.{}", imp.module, imp.orig),
                imp.module.clone(),
            ]
        };
        for owner in &owners {
            let want = Graph::card_id(owner, &raw.target);
            if self.b.card_known(&want, &raw.target, self.by_name) {
                r.chosen = Some(want);
                r.conf = Confidence::Exact;
                r.imported = Some(import_label(&imp));
                return;
            }
        }
        let cls_id = Graph::card_id(&imp.module, &imp.orig);
        if let Some(mid) = self.b.find_method(&cls_id, &raw.target, 0) {
            r.chosen = Some(mid);
            r.conf = Confidence::Exact;
            r.imported = Some(import_label(&imp));
        }
    }

    pub(crate) fn attr_from_ctor(&self, raw: &RawCall, caller: &Caller, r: &mut Resolution) {
        let Some(ctor) = &raw.ctor else {
            return;
        };
        match self.b.resolve_class(caller.from, ctor) {
            Some(cls_id) => {
                if let Some(mid) = self.b.find_method(&cls_id, &raw.target, 0) {
                    r.chosen = Some(mid);
                    r.conf = Confidence::Exact;
                    r.typed = Some(format!("{ctor}() → {}", text::short_name(&cls_id)));
                }
            }
            None => {
                if let Some(imp) = self.b.import_of(caller.from, &caller.module, ctor) {
                    r.typed = Some(format!("{ctor}() → 外部（{}）", imp.module));
                    r.imported = Some(import_label(imp));
                }
            }
        }
    }
}

