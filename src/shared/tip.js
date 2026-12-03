// shared/tip.js
// 一个跟着鼠标的只读提示：注释和 docstring 用它显示，不抢焦点、不拦事件。
import { h } from "./dom.js";

let tip = null;

function ensure() {
  if (tip) return tip;
  tip = h("div", { class: "doc-tip" });
  tip.hidden = true;
  document.body.appendChild(tip);
  return tip;
}

export function showTip(text, ev) {
  if (!text) return;
  const el = ensure();
  el.textContent = text;
  el.hidden = false;
  const pad = 14;
  const r = el.getBoundingClientRect();
  let x = (ev.clientX || 0) + pad;
  let y = (ev.clientY || 0) + pad;
  if (x + r.width > window.innerWidth - 8) x = window.innerWidth - r.width - 8;
  if (y + r.height > window.innerHeight - 8) y = (ev.clientY || 0) - r.height - pad;
  el.style.left = Math.max(8, x) + "px";
  el.style.top = Math.max(8, y) + "px";
}

export function hideTip() {
  if (tip) tip.hidden = true;
}
