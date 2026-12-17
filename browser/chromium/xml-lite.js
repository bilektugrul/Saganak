// A service worker has no DOMParser. This reads the XML of a DASH manifest into elements that answer the few
// queries manifest.js makes: tag names, descendants, ":scope > Tag", attributes and text.
if (typeof DOMParser === "undefined") {
  class Node {
    constructor(name, attrs, parent) {
      this.name = name;
      this.attrs = attrs;
      this.parent = parent;
      this.children = [];
      this.text = "";
    }
    getAttribute(name) {
      return Object.prototype.hasOwnProperty.call(this.attrs, name) ? this.attrs[name] : null;
    }
    get textContent() {
      return this.text + this.children.map((c) => c.textContent).join("");
    }
    *walk() {
      for (const c of this.children) {
        yield c;
        yield* c.walk();
      }
    }
    querySelectorAll(selector) {
      const direct = selector.startsWith(":scope >");
      const tag = selector.replace(":scope >", "").trim();
      const pool = direct ? this.children : [...this.walk()];
      return pool.filter((n) => n.name === tag || n.name.endsWith(":" + tag));
    }
    querySelector(selector) {
      return this.querySelectorAll(selector)[0] || null;
    }
  }
  const attrPattern = /([\w:.-]+)\s*=\s*("([^"]*)"|'([^']*)')/g;
  const decode = (s) => s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&amp;/g, "&");
  globalThis.DOMParser = class {
    parseFromString(text) {
      const root = new Node("#document", {}, null);
      let current = root;
      const tokens = /<!--[\s\S]*?-->|<!\[CDATA\[([\s\S]*?)\]\]>|<[?!][^>]*>|<\/([\w:.-]+)\s*>|<([\w:.-]+)((?:\s+[^>]*?)?)(\/?)>|([^<]+)/g;
      let m;
      while ((m = tokens.exec(text))) {
        if (m[1] !== undefined) current.text += m[1];
        else if (m[2]) current = current.parent || root;
        else if (m[3]) {
          const attrs = {};
          let a;
          attrPattern.lastIndex = 0;
          while ((a = attrPattern.exec(m[4] || ""))) attrs[a[1]] = decode(a[3] ?? a[4] ?? "");
          const node = new Node(m[3], attrs, current);
          current.children.push(node);
          if (!m[5]) current = node;
        } else if (m[6]) current.text += decode(m[6]);
      }
      return root;
    }
  };
}
