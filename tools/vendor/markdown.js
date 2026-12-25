import DOMPurify from "dompurify";
import { marked } from "marked";

// Markdown to HTML that is safe to insert: model output is untrusted, and the
// page it is shown in can call into the host.
export function render(text) {
  // No images: the page cannot load remote ones, so they only show as broken.
  return DOMPurify.sanitize(marked.parse(text, { gfm: true, breaks: true }), { FORBID_TAGS: ["img"] });
}
