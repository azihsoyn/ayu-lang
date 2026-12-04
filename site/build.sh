#!/bin/sh
# Generates the book's sources from the repository, then runs mdBook.
#
#   site/build.sh          build the site into site/book
#   site/build.sh serve    build, serve on http://localhost:3000 and open it
set -e
cd "$(dirname "$0")"
cargo run --quiet --locked -p ayu-site-gen
command=${1:-build}
[ $# -gt 0 ] && shift
case "$command" in
  serve) exec mdbook serve . --open "$@" ;;
  *) exec mdbook "$command" . "$@" ;;
esac
