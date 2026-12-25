// The files of the json benchmarks (../rust-serde has them all) read with
// simdjson, the C++ library simd-json ports to Rust
// (https://github.com/simdjson/simdjson, Apache 2.0 or MIT; build.sh fetches
// its single-header release):
//
//     ayu-bench-simdjson-cpp dom|ondemand [--runs N] [--data DIR] [name...]
//
// Prints `name result ns ns ...`, the time of each run, counted as the
// others count: one for each value, and the bytes of each string and key.
// `dom` reads each file into simdjson's DOM, which keeps the decoded strings
// in the parser (so the tree is of use while the parser is kept, and until
// it parses again), and walks it. `ondemand` reads each value where it is
// as the count asks for it, and reads every number and literal so that the
// whole text is checked, as the others check it. Both reuse one parser, as
// simdjson's documentation says to; the padded copy of the text simdjson
// reads is made once, outside the time.
#include "simdjson.h"

#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <utility>
#include <vector>

using namespace simdjson;

static int64_t count_dom(dom::element e) {
  switch (e.type()) {
  case dom::element_type::STRING:
    return 1 + int64_t(std::string_view(e).size());
  case dom::element_type::ARRAY: {
    int64_t n = 1;
    for (dom::element x : dom::array(e)) n += count_dom(x);
    return n;
  }
  case dom::element_type::OBJECT: {
    int64_t n = 1;
    for (dom::key_value_pair f : dom::object(e)) n += int64_t(f.key.size()) + count_dom(f.value);
    return n;
  }
  default:
    return 1;
  }
}

static int64_t count_value(ondemand::value v);

static int64_t count_array(ondemand::array a) {
  int64_t n = 1;
  for (auto x : a) {
    ondemand::value v;
    if (std::move(x).get(v)) std::abort();
    n += count_value(v);
  }
  return n;
}

static int64_t count_object(ondemand::object o) {
  int64_t n = 1;
  for (auto f : o) {
    ondemand::field field;
    if (std::move(f).get(field)) std::abort();
    n += int64_t(field.unescaped_key().value().size()) + count_value(field.value());
  }
  return n;
}

static int64_t count_value(ondemand::value v) {
  switch (v.type().value()) {
  case ondemand::json_type::string:
    return 1 + int64_t(v.get_string().value().size());
  case ondemand::json_type::array:
    return count_array(v.get_array().value());
  case ondemand::json_type::object:
    return count_object(v.get_object().value());
  case ondemand::json_type::number:
    (void)v.get_number().value();
    return 1;
  case ondemand::json_type::boolean:
    (void)v.get_bool().value();
    return 1;
  default:
    if (!v.is_null().value()) std::abort();
    return 1;
  }
}

static int64_t count_document(ondemand::document &d) {
  switch (d.type().value()) {
  case ondemand::json_type::array:
    return count_array(d.get_array().value());
  case ondemand::json_type::object:
    return count_object(d.get_object().value());
  default:
    return count_value(d.get_value().value());
  }
}

struct File {
  const char *name;
  const char *file;
};

static const File FILES[] = {
    {"json_twitter", "twitter.json"},       {"json_citm", "citm_catalog.json"},
    {"json_canada", "canada.json"},         {"json_github", "github_events.json"},
    {"json_gsoc", "gsoc-2018.json"},        {"json_marine", "marine_ik.json"},
    {"json_instruments", "instruments.json"}, {"json_random", "random.json"},
    {"json_fhir", "synthea_fhir.json"},     {"json_gosource", "golang_source.json"},
    {"json_unicode", "string_unicode.json"},
};

int main(int argc, char **argv) {
  if (argc < 2 || (strcmp(argv[1], "dom") != 0 && strcmp(argv[1], "ondemand") != 0)) {
    fprintf(stderr, "say `dom` or `ondemand` first\n");
    return 2;
  }
  bool dom_mode = strcmp(argv[1], "dom") == 0;
  int runs = 5;
  std::string data = "../../data";
  std::vector<std::string> names;
  for (int i = 2; i < argc; i++) {
    if (strcmp(argv[i], "--runs") == 0 && i + 1 < argc) {
      runs = atoi(argv[++i]);
    } else if (strcmp(argv[i], "--data") == 0 && i + 1 < argc) {
      data = argv[++i];
    } else {
      names.push_back(argv[i]);
    }
  }
  dom::parser dp;
  ondemand::parser op;
  for (const File &f : FILES) {
    bool wanted = names.empty();
    for (auto &n : names) wanted = wanted || n == f.name;
    padded_string text;
    // A file that was not fetched is left out, as the runner does.
    if (!wanted || padded_string::load(data + "/" + f.file).get(text)) continue;
    int64_t rounds = 20000000 / int64_t(text.size()) + 1;
    int64_t result = 0;
    printf("%s", f.name);
    std::string times;
    for (int r = 0; r < (runs > 0 ? runs : 1); r++) {
      auto start = std::chrono::steady_clock::now();
      int64_t total = 0;
      for (int64_t k = 0; k < rounds; k++) {
        if (dom_mode) {
          dom::element root;
          if (dp.parse(text).get(root)) std::abort();
          total += count_dom(root);
        } else {
          ondemand::document d;
          if (op.iterate(text).get(d)) std::abort();
          total += count_document(d);
          if (!d.at_end()) std::abort();
        }
      }
      auto ns = std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - start).count();
      result = total;
      times += " " + std::to_string(ns);
    }
    printf(" %lld%s\n", (long long)result, times.c_str());
  }
  return 0;
}
