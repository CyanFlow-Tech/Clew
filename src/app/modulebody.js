// 正文按语句分页，展开列表或字典时单独读取内容。
import { h } from "../shared/dom.js";
import { graph } from "./dom.js";
import { desktopApi } from "./env.js";
import { card, store } from "./store.js";
import { renderLine } from "./highlight.js";
import { expand } from "./place.js";
import { relayout } from "./layout.js";

function button(text, action) {
  const el = h("button", { type: "button", text });
  el.onclick = (ev) => {
    ev.stopPropagation();
    action();
  };
  return el;
}

function pager(host, page, offset, load) {
  if (!offset && !page.more) return;
  const nav = h("div", { class: "module-nav" });
  const prev = button("上一页", () => load(offset - page.size));
  const next = button("下一页", () => load(offset + page.size));
  prev.disabled = !offset;
  next.disabled = !page.more;
  nav.append(prev, h("span", { text: offset / page.size + 1 }), next);
  host.appendChild(nav);
}

function codeLine(list, id, row) {
  renderLine({ line: { ...row, k: "stmt" }, annotations: row.notes }, list, id);
  const el = list.lastElementChild;
  if (row.assignment) {
    el.classList.add("module-assignment");
    el.querySelector(".lnum").title = "全局赋值";
  }
  if (row.target) {
    const code = el.querySelector(".line-code");
    code.title = "展开 " + row.target;
    code.classList.add("module-link");
    code.onclick = () => expand(row.target, id);
  }
  return el;
}

function setGutter(list, rows) {
  list.style.setProperty("--comment-mark-count", Math.max(1, ...rows.map(row => row.notes.length)));
}

export function renderModuleBody(id, host, limit, head, finish) {
  const rec = card(id);
  const node = store.NODES[id];
  host.classList.add("module-body");

  function current(el) {
    return store.NODES[id] === node && rec.el?.contains(el);
  }

  function request(view, offset, line = 1) {
    return desktopApi.invoke("module_body", { module: node.module, view, offset, line });
  }

  // 按钮始终留在语句首行右侧，只替换它下方的代码。
  function foldable(list, row, index) {
    const block = h("div", { class: "module-fold" });
    const preview = codeLine(block, id, row);
    const toggle = button("展开", () => {
      if (preview.parentNode === block) {
        const detail = h("div", { class: "module-detail" });
        preview.replaceWith(detail);
        toggle.textContent = "收起";
        toggle.setAttribute("aria-expanded", "true");
        show(detail, 0);
      } else {
        block.firstElementChild.replaceWith(preview);
        toggle.textContent = "展开";
        toggle.setAttribute("aria-expanded", "false");
        relayout();
      }
    });
    toggle.setAttribute("aria-expanded", "false");
    block.appendChild(toggle);
    list.appendChild(block);

    async function show(panel, offset) {
      panel.replaceChildren(h("div", { class: "ln", text: "读取中…" }));
      try {
        const page = await request("statement", offset, index);
        if (!current(panel)) return;
        panel.replaceChildren();
        pager(panel, page, offset, next => show(panel, next));
        const first = page.rows[0];
        if (first && offset === 0) {
          first.assignment = row.assignment;
          first.target = row.target;
          first.notes = [...row.notes, ...first.notes];
        }
        setGutter(panel, page.rows);
        for (const part of page.rows) codeLine(panel, id, part);
      } catch (err) {
        if (!current(panel)) return;
        panel.replaceChildren(h("div", { class: "ln", text: String(err) }));
      }
      relayout();
    }
  }

  let maxLine = 0;
  let marks = 1;

  function appendPage(page, offset) {
    const list = h("div", { class: "module-rows" });
    let displayed = 0;
    function append(row, index) {
      maxLine = Math.max(maxLine, row.ln);
      marks = Math.max(marks, row.notes.length);
      if (row.expandable) foldable(list, row, index);
      else codeLine(list, id, row);
      displayed++;
    }

    for (const [i, row] of page.rows.entries()) {
      if (displayed >= limit) break;
      append(row, offset + i + 1);
      for (const part of row.continuation || []) {
        if (displayed >= limit) break;
        append(part);
      }
    }
    host.style.setProperty("--line-number-width", Math.max(3, String(maxLine).length) + "rch");
    host.style.setProperty("--comment-mark-count", marks);
    host.appendChild(list);
    if (page.rows.some(row => row.assignment) && !head.querySelector(".assignment-key")) {
      head.querySelector(".t").after(h("span", { class: "kindbadge assignment-key", text: "全局赋值" }));
    }
    if (!offset) {
      node.bodyLineCount = page.total_lines;
      finish(page.total_lines);
    }
    if (page.more && limit === Infinity) watchNext(list, offset + page.size);
  }

  // 全文跟随画布滚动，接近页尾时才追加下一批语句。
  function watchNext(list, offset) {
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      if (current(list)) load(offset);
    }, { root: graph, rootMargin: "600px 0px" });
    observer.observe(list.lastElementChild);
    rec.bodyObserver = observer;
  }

  async function load(offset) {
    const status = h("div", { class: "ln", text: "读取中…" });
    host.appendChild(status);
    try {
      const page = await request("outline", offset);
      if (!current(status)) return;
      if (!offset) rec.bodyPage = page;
      status.remove();
      appendPage(page, offset);
    } catch (err) {
      if (!current(status)) return;
      status.textContent = String(err);
      status.title = String(err);
      status.appendChild(button("重试", () => {
        status.remove();
        load(offset);
      }));
    }
    if (host.isConnected) relayout();
  }

  if (rec.bodyPage) appendPage(rec.bodyPage, 0);
  else load(0);
}
