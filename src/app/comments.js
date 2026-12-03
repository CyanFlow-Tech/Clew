import { h } from "../shared/dom.js";
import { hideTip, showTip } from "../shared/tip.js";

export function isCodeLine(line) {
  return line.k !== "comment";
}

// Source ranges belong to annotations. Their visible anchors belong to the card rows.
export function projectCardRows(lines) {
  const rows = [];
  let pending = [];
  for (const line of lines) {
    if (!isCodeLine(line)) {
      pending.push({
        text: line.text,
        startLine: line.ln,
        endLine: line.ln + line.text.split("\n").length - 1,
      });
      continue;
    }
    if (line.comment) pending.push({ text: line.comment });
    rows.push({ line, annotations: pending });
    pending = [];
  }
  const last = rows.at(-1);
  if (last && pending.length) last.annotations = last.annotations.concat(pending);
  return { rows, unanchored: last ? [] : pending };
}

export function renderCommentGutter(annotations) {
  const gutter = h("span", { class: "comment-gutter" });
  for (const { text, startLine, endLine } of annotations) {
    const hasRange = startLine !== undefined;
    gutter.appendChild(h("span", {
      class: hasRange ? "cmt-mark cmt-range" : "cmt-mark",
      text: "#",
      dataset: hasRange ? { comment: text, startLine, endLine } : { comment: text },
    }));
  }
  return gutter;
}

// Delegated so cloned cards can show the same tips in the focus view.
function showCommentTip(ev) {
  if (!ev.target.matches?.(".cmt-mark")) return;
  const { comment, startLine, endLine } = ev.target.dataset;
  if (startLine === undefined) {
    showTip(comment, ev);
    return;
  }
  const range = startLine === endLine ? startLine : `${startLine}–${endLine}`;
  showTip(`第 ${range} 行\n${comment}`, ev);
}

document.addEventListener("pointerover", showCommentTip);
document.addEventListener("pointermove", showCommentTip);
document.addEventListener("pointerout", function (ev) {
  if (ev.target.matches?.(".cmt-mark")) hideTip();
});
