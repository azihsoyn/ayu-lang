// Ayu code that runs in the page.
//
// A code block marked `ayu,run`, and the element `#ayu-playground`, become an
// editor with a Run button. The program is compiled by the Ayu compiler built
// for WebAssembly, and run by the runtime of `ayu build --target web`, both
// in a worker (playground/worker.js), so a program that never ends can be
// stopped. Nothing is sent to a server.
//
// A web app (`std/browser`) keeps running in the worker. Its page is drawn
// under the editor, and the page's events are sent back to it.
//
// The bar under an editor (Run, Test, Reset, the examples, what the last run
// did) is itself an Ayu app, site/controls, made with `browser.program(...).js(...)`:
// it decides what the bar offers and says, and emits what this script is to
// do; this script tells it what happened. The tour's navigation
// (site/lessons), the playground page (site/play) and the benchmarks page
// (site/bench) are three more.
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

  // ------------------------------------------------------------ the bar

  var modules = {}; // The site's own apps, each fetched once: name -> bytes.

  /**
   * Starts the site's app `name` (playground/<name>.wasm) in `mount`. Returns
   * `send(type, value)`, which tells it a message (`{ type, value }`, as JSON)
   * and keeps those sent while it starts until it has, and `ready`, which
   * resolves with the app once it has started.
   */
  function startApp(name, mount, onEmit) {
    runtime = runtime || import(new URL("playground/ayu.js", root));
    modules[name] =
      modules[name] ||
      fetch(new URL("playground/" + name + ".wasm", root)).then(function (response) {
        if (!response.ok) throw new Error("no " + name + ".wasm");
        return response.arrayBuffer();
      });
    var app = null;
    var waiting = [];
    var ready = Promise.all([runtime, modules[name]]).then(function (loaded) {
      return loaded[0].start(loaded[1], mount, { onEmit: onEmit }).then(function (started) {
        app = started;
        waiting.forEach(function (message) {
          started.send(message);
        });
        waiting = [];
        return started;
      });
    });
    return {
      ready: ready,
      send: function (type, value) {
        var message = value === undefined ? { type: type } : { type: type, value: value };
        if (app) app.send(message);
        else waiting.push(message);
      },
    };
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

    // The bar's app draws into this.
    var bar = element("div");

    var preview = element("div", "ayu-preview");
    preview.hidden = true;
    var output = element("pre", "ayu-output");
    output.hidden = true;
    box.appendChild(area);
    box.appendChild(bar);
    box.appendChild(preview);
    box.appendChild(output);

    var self = { box: box, onChange: null, onExample: null, onRan: null };
    var controls = null; // The bar's app, from `attach` on.

    /**
     * Tells the bar what happened: a `FromPage` of site/controls, as JSON
     * (`{ type: "Done", value: { ... } }`).
     */
    function tell(type, value) {
      controls.send(type, value);
    }

    /** What the bar asks for: a `ToPage` of site/controls. */
    function onEmit(message) {
      if (message.type === "Run") execute(message.value.mode === "Testing" ? "test" : "run");
      else if (message.type === "Reset") reset();
      else if (message.type === "Example" && self.onExample) self.onExample(message.value.index);
    }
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
            tell("Stopped");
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
      // The bar offers Test when there is a test to run.
      tell("Edited", { source: text });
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

    /** Runs the editor's program (`mode` "run") or its tests ("test"). */
    function execute(mode) {
      output.textContent = "";
      output.hidden = true;
      var started = performance.now();
      events = events.then(clearPreview);
      run(input.value, mode, print, draw).then(function (done) {
        var ms = Math.round(performance.now() - started);
        if (done.app) appOwner = self;
        else if (done.status === "ok" && output.hidden) show("(the program printed nothing)\n", false);
        else if (done.status !== "ok" && done.status !== "stopped") show(done.message + "\n", true);
        // The bar says how it ended.
        tell("Done", { status: done.status, ms: ms, app: Boolean(done.app) });
        if ((done.status === "ok" || done.app) && self.onRan) self.onRan();
      });
    }

    /** Puts the first program back. */
    function reset() {
      self.set(source);
      output.textContent = "";
      output.hidden = true;
      if (appOwner === self) appOwner = null;
      events = events.then(clearPreview);
      if (self.onChange) self.onChange(source);
    }

    self.set = function (text) {
      input.value = text;
      render();
    };
    /** Makes `text` the program the editor starts with, and Reset puts back. */
    self.begin = function (text) {
      source = text;
      self.set(text);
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
        tell("RunKey");
      } else if (event.key === "Tab" && !event.shiftKey && !event.altKey) {
        // Two spaces, as `ayu fmt` indents. Escape leaves the editor first,
        // so the keyboard can still move past it.
        event.preventDefault();
        document.execCommand("insertText", false, "  ");
      } else if (event.key === "Escape") {
        input.blur();
      }
    });
    self.attach = function (place) {
      place.replaceWith(box);
      matchFont();
      controls = startApp("controls", bar, onEmit);
      controls.ready.catch(function (e) {
        show("the editor's controls could not start: " + e.message + "\n", true);
      });
      self.set(source);
    };
    /** The examples the bar offers. */
    self.offer = function (names) {
      tell("Examples", { names: names });
    };
    return self;
  }

  // ------------------------------------------------------------- the page

  // Runnable blocks: mdBook gives ```ayu,run the classes `language-ayu run`.
  var editors = [];
  document.querySelectorAll("pre > code.language-ayu.run").forEach(function (code) {
    var e = editor(code.textContent.replace(/\n$/, ""));
    e.attach(code.parentElement);
    editors.push(e);
  });

  // A tour lesson: its navigation is the app site/lessons, told the lessons
  // (playground/lessons.json), this one, and those done before (kept in the
  // browser's storage).
  var nav = document.querySelector(".ayu-tour-place[data-page]");
  if (nav) {
    var DONE = "ayu-tour-done";
    var done = [];
    try {
      done = JSON.parse(localStorage.getItem(DONE) || "[]");
      if (!Array.isArray(done)) done = [];
    } catch (e) {
      done = [];
    }
    var lessons = fetch(new URL("playground/lessons.json", root)).then(function (response) {
      return response.ok ? response.json() : [];
    });
    // The built site's links have no `.html`, and its pages say their address;
    // mdBook's own server (site/build.sh serve) needs the files' names.
    var ending = document.querySelector('link[rel="canonical"]') ? "" : ".html";
    var tour = startApp("lessons", nav, function (message) {
      if (message.type === "Open") {
        location.href = new URL(message.value.page + ending, location.href).href;
      } else if (message.type === "Remember") {
        try {
          localStorage.setItem(DONE, JSON.stringify(message.value.pages));
        } catch (e) {
          // Storage may be turned off; the marks then last for the visit.
        }
      }
    });
    lessons
      .then(function (listed) {
        tour.send("Opened", { lessons: listed, page: nav.dataset.page, ending: ending, runs: editors.length > 0, done: done });
      })
      .catch(function () {});
    editors.forEach(function (e) {
      e.onRan = function () {
        tour.send("Ran");
      };
    });
    tour.ready.catch(function () {});
  }

  // A benchmarks page: the app site/bench, given the measurements of the
  // page's kind (those in bench-results/index.json) and each one it asks for.
  var measured = document.getElementById("ayu-bench");
  if (measured) {
    var read = function (file) {
      return fetch(new URL("bench-results/" + file, root)).then(function (response) {
        if (!response.ok) throw new Error("no " + file);
        return response.json();
      });
    };
    var bench = startApp("bench", measured, function (message) {
      if (message.type !== "Fetch") return;
      var file = message.value.file;
      read(file)
        .then(function (report) {
          bench.send("Measured", { file: file, report: report });
        })
        .catch(function () {
          bench.send("Unread", { file: file });
        });
    });
    bench.ready.catch(function (e) {
      measured.textContent = "the benchmarks could not be shown: " + e.message;
    });
    read("index.json")
      .catch(function () {
        return { files: [] };
      })
      .then(function (index) {
        var kind = measured.dataset.kind;
        bench.send("Index", {
          files: index.files.filter(function (f) {
            return f.kind === kind;
          }),
        });
      });
  }

  // The playground page: an editor, the examples, and a link to the code.
  // Which program the editor starts with, the address that links to it and
  // the examples are decided by the app site/play; this script does what it
  // asks and tells it what happened.
  var place = document.getElementById("ayu-playground");
  if (place) {
    var play = editor("");
    play.attach(place);
    var mount = element("div");
    play.box.after(mount);
    var opened = false; // Whether it has said what the editor starts with.
    var page = startApp("play", mount, function (message) {
      var v = message.value;
      if (message.type === "Load") {
        // The first program is the one Reset puts back.
        if (opened) play.set(v.source);
        else play.begin(v.source);
        opened = true;
      } else if (message.type === "Address") {
        history.replaceState(null, "", v.hash === "" ? location.pathname : v.hash);
      } else if (message.type === "Offer") {
        play.offer(v.names);
      } else if (message.type === "CopyLink") {
        var copied = navigator.clipboard ? navigator.clipboard.writeText(location.href) : Promise.reject();
        copied.then(
          function () {
            page.send("Copied", { ok: true });
          },
          function () {
            page.send("Copied", { ok: false });
          },
        );
      }
    });
    page.ready.catch(function (e) {
      mount.textContent = "the playground could not start: " + e.message;
    });
    page.send("Opened", { hash: location.hash });
    // `replaceState` does not fire this, so it is a link pasted or Back.
    window.addEventListener("hashchange", function () {
      page.send("Followed", { hash: location.hash });
    });
    play.onChange = function (text) {
      page.send("Edited", { source: text });
    };
    play.onExample = function (i) {
      page.send("Picked", { index: i });
    };
    fetch(new URL("playground/examples.json", root))
      .then(function (response) {
        return response.ok ? response.json() : [];
      })
      .then(function (examples) {
        if (examples.length > 0) page.send("Examples", { examples: examples });
      })
      .catch(function () {});
  }
})();
