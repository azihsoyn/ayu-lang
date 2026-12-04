// Ayu code that runs in the page.
//
// A code block marked `ayu,run`, and the element `#ayu-playground`, become an
// editor with a Run button. The program is compiled by the Ayu compiler built
// for WebAssembly, and run by the runtime of `ayu build --target web`, both
// in a worker (playground/worker.js), so a program that never ends can be
// stopped. Nothing is sent to a server.
//
// A web app (`std/html`) keeps running in the worker. Its page is drawn
// under the editor, and the page's events are sent back to it.
(function () {
  "use strict";

  var TIMEOUT_MS = 5000;
  var root = new URL(typeof path_to_root === "string" ? path_to_root : "", document.baseURI);

  // ------------------------------------------------------------ the worker

  var worker = null;
  var current = null; // The request in progress: { id, onLines, onPage, finish, timer }.
  var nextId = 1;
  var appOwner = null; // The editor whose web app the worker is running.

  function startWorker() {
    worker = new Worker(new URL("playground/worker.js", root), { type: "module" });
    worker.onmessage = function (event) {
      var message = event.data;
      if (!current || message.id !== current.id) return;
      if (message.lines) current.onLines(message.lines);
      if (message.page) current.onPage(message.page);
      if (message.done) end(message.done);
    };
    worker.onerror = function (event) {
      end({ status: "broken", message: event.message || "the playground could not start" });
    };
  }

  function end(done) {
    if (!current) return;
    clearTimeout(current.timer);
    var finish = current.finish;
    current = null;
    finish(done);
  }

  function stop(done) {
    if (!current) return;
    // The only way to stop a running program is to end its worker.
    worker.terminate();
    worker = null;
    dropApp();
    end(done);
  }

  /** The worker's web app is gone: its page no longer answers. */
  function dropApp() {
    var owner = appOwner;
    appOwner = null;
    if (owner) owner.appEnded();
  }

  /** Sends `message` to the worker; resolves with how it was done. */
  function ask(message, onLines, onPage) {
    if (!worker) startWorker();
    return new Promise(function (finish) {
      var id = nextId++;
      var timer = setTimeout(function () {
        stop({
          status: "trap",
          message: "stopped after " + TIMEOUT_MS / 1000 + " seconds (does a loop never end?)",
        });
      }, TIMEOUT_MS);
      current = { id: id, onLines: onLines, onPage: onPage, finish: finish, timer: timer };
      message.id = id;
      worker.postMessage(message);
    });
  }

  /**
   * Compiles `source` and runs it (`mode` "run") or its tests ("test").
   * `onLines` gets what is printed, as it goes, and `onPage` the page of a
   * web app. The program replaces the one running.
   */
  function run(source, mode, onLines, onPage) {
    stop({ status: "stopped" });
    dropApp();
    return ask({ source: source, mode: mode }, onLines, onPage);
  }

  // ------------------------------------------------------- a web app's page

  var runtime = null; // playground/ayu.js, which draws a page.

  var BLOCKED_TAGS = /^(script|iframe|frame|object|embed|link|meta|base)$/i;
  var BLOCKED_VALUE = /^\s*(javascript|vbscript|data):/i;

  /**
   * The page a program describes, without what could run code of its own: a
   * link to this page can hold any program, and its page is drawn in this
   * document. Events reach the program only through `html.on`.
   */
  function harmless(nodes) {
    return nodes.map(function (n) {
      if (n.text !== undefined) return n;
      var attrs = {};
      Object.keys(n.attrs).forEach(function (name) {
        if (/^(on|srcdoc$)/i.test(name) || BLOCKED_VALUE.test(n.attrs[name])) return;
        attrs[name] = n.attrs[name];
      });
      return {
        tag: BLOCKED_TAGS.test(n.tag) || !/^[a-z][a-z0-9-]*$/i.test(n.tag) ? "span" : n.tag,
        attrs: attrs,
        events: n.events,
        children: harmless(n.children),
      };
    });
  }

  // ------------------------------------------------------------ an editor

  function highlight(text) {
    if (typeof hljs === "undefined" || !hljs.getLanguage("ayu")) return null;
    try {
      return hljs.highlight("ayu", text, true).value;
    } catch (e) {
      return hljs.highlight(text, { language: "ayu" }).value;
    }
  }

  function element(tag, className, text) {
    var el = document.createElement(tag);
    if (className) el.className = className;
    if (text) el.textContent = text;
    return el;
  }

  /** An editor holding `source`. Returns it with `set(text)` and `onChange`. */
  function editor(source) {
    var box = element("div", "ayu-play");
    var area = element("div", "ayu-editor");
    var pre = element("pre");
    var code = element("code", "language-ayu hljs");
    var input = element("textarea");
    input.spellcheck = false;
    input.setAttribute("autocapitalize", "off");
    input.setAttribute("autocomplete", "off");
    input.setAttribute("autocorrect", "off");
    input.setAttribute("aria-label", "Ayu code");
    pre.setAttribute("aria-hidden", "true");
    pre.appendChild(code);
    area.appendChild(pre);
    area.appendChild(input);

    var bar = element("div", "ayu-bar");
    var runButton = element("button", "ayu-run", "Run");
    var testButton = element("button", "ayu-test", "Test");
    var resetButton = element("button", "ayu-reset", "Reset");
    var status = element("span", "ayu-status");
    runButton.type = testButton.type = resetButton.type = "button";
    testButton.title = "Run the test blocks";
    runButton.title = "Run (Ctrl+Enter)";
    bar.appendChild(runButton);
    bar.appendChild(testButton);
    bar.appendChild(resetButton);
    bar.appendChild(status);

    var preview = element("div", "ayu-preview");
    preview.hidden = true;
    var output = element("pre", "ayu-output");
    output.hidden = true;
    box.appendChild(area);
    box.appendChild(bar);
    box.appendChild(preview);
    box.appendChild(output);

    var self = { box: box, bar: bar, onChange: null };
    var tree = []; // The page the preview shows.
    var events = Promise.resolve(); // The app handles one event at a time.

    function draw(page) {
      page = harmless(page);
      runtime = runtime || import(new URL("playground/ayu.js", root));
      events = events.then(function () {
        return runtime.then(function (ayu) {
          preview.hidden = false;
          preview.classList.remove("ayu-ended");
          ayu.draw(preview, tree, page, handle);
          tree = page;
        });
      });
    }

    /** An event of the preview: the app handles it and draws its next page. */
    function handle(handler, value) {
      events = events.then(function () {
        if (appOwner !== self || current) return null;
        return ask({ event: { handler: handler, value: value } }, print, draw).then(
          function (done) {
            if (done.status === "ok" || done.status === "stopped") return;
            status.textContent = "stopped";
            show(done.message + "\n", true);
            if (appOwner === self) dropApp();
          },
        );
      });
    }

    function print(lines) {
      show(lines.join("\n") + "\n", false);
    }

    function clearPreview() {
      preview.hidden = true;
      preview.textContent = "";
      tree = [];
    }

    /** The app behind the preview is gone: the page stays, but is not live. */
    self.appEnded = function () {
      preview.classList.add("ayu-ended");
    };

    function render() {
      var text = input.value;
      // A last, empty line has no height unless something is on it.
      var shown = text.endsWith("\n") || text === "" ? text + " " : text;
      var html = highlight(shown);
      if (html === null) code.textContent = shown;
      else code.innerHTML = html;
      // Test is offered when there is a test to run.
      testButton.hidden = !/^\s*test\s+"/m.test(text);
    }

    // The textarea lies over the code, so its text must be set the same way.
    function matchFont() {
      var style = getComputedStyle(code);
      ["fontFamily", "fontSize", "lineHeight", "letterSpacing", "padding"].forEach(function (p) {
        input.style[p] = style[p];
      });
    }

    function show(text, problem) {
      output.hidden = false;
      var span = element("span", problem ? "ayu-problem" : "", text);
      output.appendChild(span);
      output.scrollTop = output.scrollHeight;
    }

    function execute(mode) {
      output.textContent = "";
      output.hidden = true;
      status.textContent = "running…";
      runButton.disabled = testButton.disabled = true;
      var started = performance.now();
      events = events.then(clearPreview);
      run(input.value, mode, print, draw).then(function (done) {
        runButton.disabled = testButton.disabled = false;
        var ms = Math.round(performance.now() - started);
        if (done.status === "stopped") {
          status.textContent = "";
        } else if (done.app) {
          appOwner = self;
          status.textContent = "started in " + ms + " ms";
        } else if (done.status === "ok") {
          status.textContent = (mode === "test" ? "tested in " : "ran in ") + ms + " ms";
          if (output.hidden) show("(the program printed nothing)\n", false);
        } else {
          var tested = mode === "test" && done.status === "failure";
          status.textContent =
            done.status === "error"
              ? "did not compile"
              : done.status === "unsupported"
                ? "not in this browser"
                : tested
                  ? "tests failed"
                  : "stopped";
          show(done.message + "\n", true);
        }
      });
    }

    self.set = function (text) {
      input.value = text;
      render();
    };
    self.get = function () {
      return input.value;
    };

    input.addEventListener("input", function () {
      render();
      if (self.onChange) self.onChange(input.value);
    });
    input.addEventListener("scroll", function () {
      pre.scrollLeft = input.scrollLeft;
      pre.scrollTop = input.scrollTop;
    });
    input.addEventListener("keydown", function (event) {
      if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
        event.preventDefault();
        execute("run");
      } else if (event.key === "Tab" && !event.shiftKey && !event.altKey) {
        // Two spaces, as `ayu fmt` indents. Escape leaves the editor first,
        // so the keyboard can still move past it.
        event.preventDefault();
        document.execCommand("insertText", false, "  ");
      } else if (event.key === "Escape") {
        input.blur();
      }
    });
    runButton.addEventListener("click", function () {
      execute("run");
    });
    testButton.addEventListener("click", function () {
      execute("test");
    });
    resetButton.addEventListener("click", function () {
      self.set(source);
      output.textContent = "";
      output.hidden = true;
      status.textContent = "";
      if (appOwner === self) appOwner = null;
      events = events.then(clearPreview);
      if (self.onChange) self.onChange(source);
    });

    self.attach = function (place) {
      place.replaceWith(box);
      matchFont();
      self.set(source);
    };
    return self;
  }

  // ------------------------------------------------------------- the page

  // Runnable blocks: mdBook gives ```ayu,run the classes `language-ayu run`.
  document.querySelectorAll("pre > code.language-ayu.run").forEach(function (code) {
    editor(code.textContent.replace(/\n$/, "")).attach(code.parentElement);
  });

  // The playground page: an editor, the examples, and a link to the code.
  var place = document.getElementById("ayu-playground");
  if (place) {
    var HELLO =
      "// Edit this program, then press Run (or Ctrl+Enter).\n" +
      "fn greet(name: String) -> String = \"hello, ${name}!\"\n\n" +
      "pub fn main() with Stdio {\n" +
      "  print(greet(\"ayu\"))\n" +
      "}\n";

    var encode = function (text) {
      var bytes = new TextEncoder().encode(text);
      var binary = "";
      bytes.forEach(function (b) {
        binary += String.fromCharCode(b);
      });
      return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
    };
    var decode = function (text) {
      var binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
      var bytes = Uint8Array.from(binary, function (c) {
        return c.charCodeAt(0);
      });
      return new TextDecoder().decode(bytes);
    };
    var fromLink = null;
    try {
      var match = /^#code=(.+)$/.exec(location.hash);
      if (match) fromLink = decode(match[1]);
    } catch (e) {
      fromLink = null;
    }

    var play = editor(fromLink === null ? HELLO : fromLink);
    play.attach(place);
    // The address holds the code, so a link to the page is a link to the program.
    play.onChange = function (text) {
      history.replaceState(null, "", text === HELLO ? location.pathname : "#code=" + encode(text));
    };

    fetch(new URL("playground/examples.json", root))
      .then(function (response) {
        return response.ok ? response.json() : [];
      })
      .then(function (examples) {
        if (examples.length === 0) return;
        var select = element("select");
        select.setAttribute("aria-label", "Load an example");
        select.appendChild(new Option("Examples…", ""));
        examples.forEach(function (example, i) {
          select.appendChild(new Option(example.name, String(i)));
        });
        select.addEventListener("change", function () {
          if (select.value === "") return;
          var source = examples[Number(select.value)].source;
          play.set(source);
          play.onChange(source);
          select.value = "";
        });
        play.bar.insertBefore(select, play.bar.querySelector(".ayu-status"));
      })
      .catch(function () {});
  }
})();
