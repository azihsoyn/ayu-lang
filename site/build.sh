#!/bin/sh
# Generates the book's sources from the repository, then runs mdBook.
#
#   site/build.sh          build the site into site/book, with the landing page
#                          (site/landing) as its index.html and the articles
#                          (site/blog) in book/blog, then each page's head
#                          tags, a sitemap.xml and a robots.txt
#   site/build.sh serve    build, serve on http://localhost:3000 and open it
#                          (the book only: its index.html is the introduction)
set -e
cd "$(dirname "$0")"
# The compiler as a WebAssembly module, for the playground
# (`rustup target add wasm32-unknown-unknown`, once).
cargo build --quiet --locked --release -p ayu-playground --target wasm32-unknown-unknown
# The bar under each editor is an Ayu app (site/controls).
cargo run --quiet --locked -p ayu-lang --bin ayu -- build controls --target web \
  -o "${CARGO_TARGET_DIR:-../target}/site-controls" >/dev/null
# So is the tour's navigation (site/lessons).
cargo run --quiet --locked -p ayu-lang --bin ayu -- build lessons --target web \
  -o "${CARGO_TARGET_DIR:-../target}/site-lessons" >/dev/null
# And the playground page (site/play).
cargo run --quiet --locked -p ayu-lang --bin ayu -- build play --target web \
  -o "${CARGO_TARGET_DIR:-../target}/site-play" >/dev/null
# And the benchmarks page (site/bench).
cargo run --quiet --locked -p ayu-lang --bin ayu -- build bench --target web \
  -o "${CARGO_TARGET_DIR:-../target}/site-bench" >/dev/null
cargo run --quiet --locked -p ayu-site-gen
command=${1:-build}
[ $# -gt 0 ] && shift
case "$command" in
  serve) exec mdbook serve . --open "$@" ;;
  build)
    mdbook build . "$@"
    landing/build.sh book
    cargo run --quiet --locked -p ayu-site-gen -- blog book/blog
    cargo run --quiet --locked -p ayu-site-gen -- pages book ;;
  *) exec mdbook "$command" . "$@" ;;
esac
