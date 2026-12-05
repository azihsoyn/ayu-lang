# x

Tools that are built on Ayu and are not part of it, in the way of Go's `golang.org/x`.

- They are Ayu programs that use what the compiler writes out (`ayu endpoints`, for one),
  not the compiler itself: `ayu` knows nothing of them, and they are not in `SPEC.md`.
- They may change, or go, without the language changing. What they read is the language's
  and is kept: a tool here is also an example of how to write one elsewhere, in any
  language.
- CI formats, lints and tests them, so a change to the language that breaks one is seen.

| Tool | What it does |
| --- | --- |
| [openapi](openapi) | An OpenAPI 3.1 document from the list of `ayu endpoints` |

## openapi

```sh
ayu endpoints examples/api/main.ayu > endpoints.json
ayu run x/openapi/main.ayu -- endpoints.json "Todos" 1.0.0 > openapi.json
```

[openapi/example.json](openapi/example.json) is what it writes for `examples/api`.

| In the list | In the document |
| --- | --- |
| an endpoint | an operation: its name is the `operationId`, and `/todos/:id` is `/todos/{id}` |
| what its path and its query are read as (`http.Path[T]`, `http.Query[T]`) | parameters, one for each field of `T` |
| its body (`http.Body[T]`) | the `requestBody`, as `application/json` |
| what it gives, and its status | the response of that status; a 204 has no content |
| every other answer | the `default` response: a problem (RFC 9457), `application/problem+json` |
| a struct | an `object` schema in `components`; `additionalProperties: false` if it is strict |
| an enum of names | a `string` with an `enum` |
| an enum that holds values | a `oneOf` of objects with the name in `type` and what is held in `value` |
| an `Option` | `anyOf` the type and `null`; as a parameter, one that is not required |
| a type with type parameters | written out where it is used, with what they stand for: OpenAPI has no such types |
| `json.Value`, or a type whose JSON is written by hand | any value (`{}`) |
