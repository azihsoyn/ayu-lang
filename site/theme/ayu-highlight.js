// Highlighting for Ayu code blocks. mdBook's highlight.js does not know Ayu,
// so the language is registered here and the blocks are highlighted again.
// The keywords are not listed here: site/gen reads them from the compiler.
(function () {
  if (typeof hljs === "undefined") return;

  hljs.registerLanguage("ayu", function (hljs) {
    // Written by site/gen from the compiler's sources (theme/ayu-keywords.js).
    var keywords = window.ayuKeywords || { keyword: "", literal: "" };
    var number = {
      className: "number",
      begin: /\b\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?\b/,
    };
    var type = { className: "type", begin: /\b[A-Z][A-Za-z0-9_]*/ };
    var hole = { className: "meta ayu-hole", begin: /\?[a-z_][A-Za-z0-9_]*/ };
    var interpolation = {
      className: "subst",
      begin: /\$\{/,
      end: /\}/,
      keywords: keywords,
    };
    var string = {
      className: "string",
      begin: /"/,
      end: /"|$/,
      contains: [{ begin: /\\./ }, interpolation],
    };
    var braces = { begin: /\{/, end: /\}/, keywords: keywords };
    var inside = [string, number, type, braces];
    interpolation.contains = inside;
    braces.contains = inside;

    return {
      name: "Ayu",
      keywords: keywords,
      contains: [
        hljs.COMMENT("//", "$"),
        string,
        { className: "string", begin: /'(\\u\{[0-9a-fA-F]{1,6}\}|\\.|[^'\\])'/ },
        number,
        hole,
        {
          className: "function",
          beginKeywords: "fn",
          end: /[(\[]/,
          excludeEnd: true,
          contains: [{ className: "title", begin: /[a-z_][A-Za-z0-9_]*/ }],
        },
        type,
      ],
    };
  });

  document.querySelectorAll("code.language-ayu").forEach(function (block) {
    block.textContent = block.textContent;
    hljs.highlightBlock(block);
  });
})();
