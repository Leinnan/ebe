# OpenAPI schemas and API contracts

This chapter describes how Ebe declares OpenAPI 3.1 data schemas, checks HTTP API
contracts at compile time, and imports external OpenAPI specifications directly into the
type system. The wire serialization and runtime validation types live in `core::schema`
and `core::json`.

## Schema types

The `schema` keyword marks a type as an OpenAPI 3.1 schema (a JSON Schema 2020-12
definition). Every `schema` type implies `#[reflect]`. The compiler checks at declaration
time that every field can be represented in JSON, rejecting raw pointers, function
pointers, closures, trait objects, and maps with non-string keys.

### Constrained newtypes

A constrained newtype wraps a scalar or collection type with compiler-checked validation
facets in a `where { ... }` clause.

```ebe
pub schema Email = String where { format: "email", max_len: 254 };
pub schema PageSize = u16 where { min: 1, max: 100, default: 20 };
pub schema Slug = String where { pattern: "^[a-z0-9-]+$", min_len: 1, max_len: 64 };
```

The newtype is distinct from its base type and has the same memory layout. You cannot build
it with a struct literal. Call `T::parse(value)` (or `T::from_str(text)` for a `String`
newtype) to validate the value and obtain `Result<T, core::schema::ValidationError>`. Call
`as_inner()` to borrow the underlying value or `into_inner()` to unwrap it.

The compiler validates each constraint against the underlying type at compile time:

| Constraint | Applies to | Meaning |
| --- | --- | --- |
| `min`, `max` | numbers | Inclusive lower and upper bounds. Checked against the type's range and `min <= max`. |
| `exclusive_min`, `exclusive_max` | numbers | Strict lower and upper bounds. |
| `multiple_of` | numbers | Positive step divisor. |
| `min_len`, `max_len` | `String` | Inclusive minimum and maximum Unicode character count. |
| `pattern` | `String` | Regular expression validated at compile time and lowered to linear-time NFA bytecode. |
| `format` | `String` | Named OpenAPI string format such as `"email"`, `"uuid"`, `"date-time"`, `"date"`, `"uri"`, `"ipv4"`, `"ipv6"`, `"hostname"`, or `"byte"`. |
| `min_items`, `max_items`, `unique` | `Vec`, `Set`, `Deque` | Array length bounds and uniqueness requirement. |
| `min_props`, `max_props` | `Map`, `SortedMap` | Minimum and maximum number of map keys. |
| `default`, `example` | matching literal | Default or example value, type-checked against the schema type. |

### Schema structs and wire presence

A `schema struct` supports inline `where { ... }` constraints on fields, object-level
`#[strict]` (`additionalProperties: false`), `#[rename_all("camelCase")]`, and field-level
`#[rename("...")]`, `#[alias("...")]`, `#[read_only]`, `#[write_only]`, `#[skip]`, and
`#[deprecated]`.

```ebe
use core::schema::{Nullable, Patch};

#[strict]
#[rename_all("camelCase")]
pub schema struct User {
    #[read_only]
    pub id: String where { format: "uuid" },
    pub email: Email,
    pub display_name: String where { min_len: 1, max_len: 120 },
    pub bio: Patch<String>,
    pub avatar_url: Nullable<String>,
}
```

Four types distinguish wire presence and nullability:

| Type | Required key | Allows `null` | Behavior when omitted |
| --- | --- | --- | --- |
| `T` | yes | no | Validation error. |
| `Option<T>` | no | yes | Deserializes as `None`. |
| `Nullable<T>` | yes | yes | Validation error (`Null` requires explicit `null`). |
| `Patch<T>` | no | yes | Deserializes as `Patch::Absent` and is omitted when serialized. |

### Schema enums and discriminators

A `schema enum` declares its wire tagging representation in its header:

```ebe
pub schema enum Role { Admin, Member }

pub schema enum PaymentMethod by "kind" {
    #[rename("card")]
    Card { last4: String where { pattern: "^[0-9]{4}$" } },
    #[rename("bank")]
    Bank { iban: String where { min_len: 8 } },
}

pub schema enum Envelope by "type" content "payload" {
    Created(User),
    Deleted { id: String },
}

pub schema enum Identifier untagged {
    Numeric(u64),
    Text(Slug),
}
```

For `by "tag"`, the compiler emits an OpenAPI `oneOf` with a `discriminator` and rejects
tuple variants and any record field whose wire name collides with `tag`.

## HTTP API contracts

An `api` declaration defines an OpenAPI 3.1 HTTP contract in Ebe:

```ebe
pub api PetStore {
    info {
        title: "Pet Store",
        version: "1.0.0",
        server: "https://api.example.com/v1",
    }

    security BearerAuth: http(bearer, format: "JWT");

    GET "/pets/{id}" as get_pet(
        path id: Slug,
        header "X-Request-Id" req_id: Option<String>,
    ) -> {
        200: User,
        404: String,
    };
}
```

The compiler checks every `api` block at compile time:

- Every `{param}` in a route path must match a declared `path` parameter, and every `path`
  parameter must appear in the route path.
- Path, query, header, and cookie parameters must have scalar, `String`, unit enum, or
  scalar `schema` newtype types.
- Request bodies and response payloads must be valid OpenAPI schema types.
- Duplicate routes, duplicate operation identifiers, duplicate status codes, undeclared
  `#[auth(...)]` schemes, and non-unit `204` bodies are compile errors.
- Adding `#[conforms_to(ContractApi)]` checks at compile time that the API introduces no
  breaking changes relative to `ContractApi`.

Three compiler intrinsics expose the contract at run time:

- `schema_info::<T>()` returns `&core::schema::SchemaInfo` as static read-only data.
- `api_info::<PetStore>()` returns `&core::schema::ApiInfo` for routing with
  `core::schema::http::ApiRouter`.
- `openapi_json::<PetStore>()` returns the OpenAPI 3.1.0 JSON document as a static `str`.

## Importing external OpenAPI specifications

You can import an OpenAPI 3.1 JSON or YAML file directly into Ebe without writing
generated source files to disk.

Inside a source file:

```ebe
pub openapi petstore from "../specs/petstore.openapi.yaml";
```

Or in `ebe.toml`, to expose the specification as a package across the project:

```toml
[openapi]
petstore = { path = "specs/petstore.openapi.yaml" }
```

The compiler parses the specification, resolves local `$ref` links, boxes recursive cycles,
caches the lowered representation in `redb`, and watches the specification file for edits.
In an editor running `ebe lsp`, go-to-definition on an imported type jumps to its
definition inside the JSON or YAML file.

## Command-line tools

The `ebe openapi` subcommand operates on specifications without linking an executable:

- `ebe openapi emit [ApiName] [--format json|yaml] [-o path]` prints or writes the
  OpenAPI 3.1.0 specification for an `api` contract.
- `ebe openapi diff <baseline> <candidate>` compares two specification files, or a
  baseline file against an Ebe `api` name, and exits with status 1 on breaking changes.
- `ebe openapi validate <spec>` checks an OpenAPI 3.1 JSON or YAML file and reports
  parse or `$ref` errors.
