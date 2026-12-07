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
| [map](map) | A map of services, as a Mermaid flowchart, from `ayu caps --json` |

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

## map

```sh
ayu caps --json web/main.ayu > web.json
ayu caps --json todos/main.ayu > todos.json
ayu endpoints todos/main.ayu > todos.endpoints.json
ayu run x/map/main.ayu -- web=web.json todos@127.0.0.1=todos.json,todos.endpoints.json > map.mmd
```

A service is `name=caps.json`, with its list of endpoints after a comma if the map is to
show their number, and `name@host` when the others reach it by a host that is not its
name. [map/example.mmd](map/example.mmd) is what it writes for `examples/api` and a
caller of it ([map/example/web.json](map/example/web.json)):

```mermaid
flowchart LR
  svc_web["web<br/>listens on :443"]
  svc_todos["todos<br/>listens on 127.0.0.1:8080<br/>5 endpoints"]
  out_db_internal_5432[("db.internal:5432")]
  out_api_example_com_443(["api.example.com:443"])
  svc_web -->|"127.0.0.1:8080"| svc_todos
  svc_web --> out_db_internal_5432
  svc_web --> out_api_example_com_443
```

| In `ayu caps --json` | In the map |
| --- | --- |
| a service's `net.listen` (`[net]` in its `ayu.toml`) | its box says where it listens |
| a peer of `net.connect` whose host is another service's, or begins with it and a dot, and whose port that service listens on | an arrow to that service, with the peer on it |
| a peer with `*` (`*.internal:8080`) | a dotted arrow to every service that listens on that port |
| any other peer | a node outside the services: a database for the ports 5432 and 3306, a rounded box otherwise |
| no `net` (the program has no `[net]`) | the box says it is not limited: where it goes is not known before it runs |

The arrows are what a service may do, not what it did: `[net]` is the list the host holds
it to. Which service a peer is, is read from names and ports alone, so a peer reached
through a load balancer or by another name is drawn outside.
