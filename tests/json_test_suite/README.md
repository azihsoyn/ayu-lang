# JSONTestSuite

The files here are the `test_parsing` directory of Nicolas Seriot's
[JSONTestSuite](https://github.com/nst/JSONTestSuite), at commit
`1ef36fa01286573e846ac449e8683f8833c5b26a`, under the MIT License (`LICENSE`
here). `tests/json_test_suite.rs` reads each with `json.parse_bytes`:

- `y_` files are JSON, and are read,
- `n_` files are not, and are refused,
- `i_` files are left to the parser by RFC 8259; what `std/json` does with
  each is listed in the test, so that a change to it shows.

Two `y_` files are refused on purpose: an object with one name twice
(`std/json` takes neither field, as programs disagree on which one is meant).
