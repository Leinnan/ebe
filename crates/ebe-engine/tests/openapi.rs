//! End-to-end tests for OpenAPI 3.1 schemas, `api` contracts, runtime JSON/HTTP validation,
//! compile-time diagnostics, bidirectional YAML spec import, incremental caching, and diffing.

mod common;

use common::{Workspace, render};

fn run_files(files: &[(&str, &str)]) -> String {
    let ws = Workspace::new(files);
    let engine = ws.engine();
    let result = engine.build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let out = std::process::Command::new(exe).output().unwrap();
    assert!(
        out.status.success(),
        "program exited with {:?}\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn check_errors(src: &str) -> String {
    let ws = Workspace::single(src);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_none(), "expected compile errors, but build succeeded");
    render(&ws.root, &result)
}

#[test]
fn schema_newtypes_structs_enums_json_and_router() {
    let out = run_files(&[(
        "src/main.ebe",
        r#"
use core::schema::{Nullable, Patch, validate};
use core::schema::http::{ApiRouter, json_response};
use core::http::{Method, Request};
use core::url::Url;
use core::json;

schema Email = String where { format: "email", max_len: 120 };
schema PageSize = u16 where { min: 1, max: 100, default: 20 };
schema Slug = String where { pattern: "^[a-z0-9-]+$", min_len: 1, max_len: 32 };

#[strict]
#[rename_all("camelCase")]
schema struct Profile {
    pub email: Email,
    pub display_name: String where { min_len: 1, max_len: 40 },
    pub page_size: PageSize,
    pub bio: Patch<String>,
    pub avatar_url: Nullable<String>,
}

schema enum PaymentMethod by "kind" {
    #[rename("card")]
    Card { last4: String where { pattern: "^[0-9]{4}$" } },
    #[rename("bank")]
    Bank { iban: String where { min_len: 8 } },
}

schema enum Event by "type" content "payload" {
    Created(Slug),
    Deleted,
}

api DemoApi {
    info {
        title: "Demo API",
        version: "1.0.0",
        server: "https://api.example.com",
    }

    GET "/profiles/{slug}" as get_profile(
        path slug: Slug,
        query limit: Option<PageSize>,
    ) -> {
        200: Profile,
        404: String,
    };

    POST "/profiles" as create_profile(
        body: Profile,
    ) -> {
        201: Profile,
        422: String,
    };
}

fn main() {
    let email = Email::from_str("ada@example.com").unwrap();
    let ps = PageSize::parse(25).unwrap();
    let p = Profile {
        email,
        display_name: String::from("Ada"),
        page_size: ps,
        bio: Patch::Absent,
        avatar_url: Nullable::Null,
    };
    assert(validate(&p).is_ok());

    let encoded = json::to_string_schema(&p).unwrap();
    assert(encoded.contains("\"displayName\":\"Ada\""));
    assert(!encoded.contains("\"bio\""));
    assert(encoded.contains("\"avatarUrl\":null"));

    let decoded = json::from_str_validated::<Profile>(encoded.as_str()).unwrap();
    assert_eq(decoded.display_name.as_str(), "Ada");
    assert_eq(decoded.page_size.into_inner(), 25);

    // Reject unknown field on #[strict] struct
    let extra = "{\"email\":\"ada@example.com\",\"displayName\":\"Ada\",\"pageSize\":20,\"avatarUrl\":null,\"extra\":1}";
    assert(json::from_str_validated::<Profile>(extra).is_err());

    // Reject invalid constraint
    let bad_email = "{\"email\":\"bad\",\"displayName\":\"Ada\",\"pageSize\":20,\"avatarUrl\":null}";
    assert(json::from_str_validated::<Profile>(bad_email).is_err());

    // Internally tagged enum wire format
    let pm = PaymentMethod::Card { last4: String::from("4242") };
    let pm_json = json::to_string_schema(&pm).unwrap();
    assert(pm_json.contains("\"kind\":\"card\""));
    assert(pm_json.contains("\"last4\":\"4242\""));

    // Adjacently tagged enum wire format
    let ev = Event::Created(Slug::from_str("hello-1").unwrap());
    let ev_json = json::to_string_schema(&ev).unwrap();
    assert(ev_json.contains("\"type\":\"Created\""));
    assert(ev_json.contains("\"payload\":\"hello-1\""));

    // Compile-time OpenAPI 3.1 JSON + ApiRouter dispatch
    let spec = openapi_json::<DemoApi>();
    assert(spec.contains("\"openapi\":\"3.1.0\""));
    assert(spec.contains("\"/profiles/{slug}\""));

    let router = ApiRouter::new(api_info::<DemoApi>())
        .handle("get_profile", |ctx| {
            let slug = ctx.path("slug").unwrap_or("");
            json_response(200, &String::from(slug))
        })
        .handle("create_profile", |ctx| {
            match ctx.json_body::<Profile>() {
                Ok(prof) => json_response(201, &prof),
                Err(resp) => resp,
            }
        });

    let req_spec = Request::new(Method::Get, Url::parse("http://localhost/openapi.json").unwrap());
    let r_spec = router.dispatch(&req_spec);
    assert_eq(r_spec.status, 200);
    assert(r_spec.text_body().unwrap().contains("\"Demo API\""));

    let req_get = Request::new(Method::Get, Url::parse("http://localhost/profiles/ada-1").unwrap());
    let r_get = router.dispatch(&req_get);
    assert_eq(r_get.status, 200);
    assert_eq(r_get.text_body().unwrap().as_str(), "\"ada-1\"");

    let req_405 = Request::new(Method::Delete, Url::parse("http://localhost/profiles/ada-1").unwrap());
    assert_eq(router.dispatch(&req_405).status, 405);

    let req_404 = Request::new(Method::Get, Url::parse("http://localhost/unknown").unwrap());
    assert_eq(router.dispatch(&req_404).status, 404);

    println("ok");
}
"#,
    )]);
    assert_eq!(out, "ok\n");
}

#[test]
fn compile_time_schema_and_api_diagnostics() {
    // 1. min_len on integer
    let e = check_errors(
        r#"
schema BadLen = i32 where { min_len: 3 };
fn main() {}
"#,
    );
    assert!(e.contains("min_len"), "{e}");

    // 2. min > max
    let e = check_errors(
        r#"
schema BadRange = i32 where { min: 10, max: 5 };
fn main() {}
"#,
    );
    assert!(e.contains("lower bound") && e.contains("upper bound"), "{e}");

    // 3. invalid regex pattern
    let e = check_errors(
        r#"
schema BadRegex = String where { pattern: "[unclosed" };
fn main() {}
"#,
    );
    assert!(e.contains("regex") || e.contains("pattern"), "{e}");

    // 4. internal tag collision
    let e = check_errors(
        r#"
schema enum BadTag by "kind" {
    A { kind: String },
}
fn main() {}
"#,
    );
    assert!(e.contains("kind"), "{e}");

    // 5. tuple variant in internally tagged enum
    let e = check_errors(
        r#"
schema enum BadTuple by "kind" {
    A(i32),
}
fn main() {}
"#,
    );
    assert!(e.contains("tuple") || e.contains("internal"), "{e}");

    // 6. missing path parameter in api
    let e = check_errors(
        r#"
api BadApi {
    GET "/items/{id}" as get_item() -> { 200: String };
}
fn main() {}
"#,
    );
    assert!(e.contains("id"), "{e}");

    // 7. non-unit 204 response
    let e = check_errors(
        r#"
api Bad204 {
    DELETE "/items" as del() -> { 204: String };
}
fn main() {}
"#,
    );
    assert!(e.contains("204"), "{e}");

    // 8. undeclared #[auth(...)]
    let e = check_errors(
        r#"
api BadAuth {
    #[auth("missing_scheme")]
    GET "/secret" as secret() -> { 200: String };
}
fn main() {}
"#,
    );
    assert!(e.contains("missing_scheme"), "{e}");

    // 9. raw struct literal blocked on schema newtype
    let e = check_errors(
        r#"
schema Age = u8 where { max: 150 };
fn main() {
    let _ = Age { value: 200 };
}
"#,
    );
    assert!(e.contains("Age::parse") || e.contains("newtype"), "{e}");
}

#[test]
fn bidirectional_openapi_yaml_import_incremental_and_origin() {
    let spec_v1 = r#"
openapi: 3.1.0
info:
  title: Pet Store
  version: 1.0.0
paths:
  /pets/{petId}:
    get:
      operationId: get_pet
      parameters:
        - name: petId
          in: path
          required: true
          schema:
            type: string
      responses:
        '200':
          description: ok
          content:
            application/json:
              schema:
                $ref: '#/components/schemas/Pet'
components:
  schemas:
    Pet:
      type: object
      required: [id, name]
      properties:
        id:
          type: integer
          format: int64
          minimum: 1
        name:
          type: string
          minLength: 1
"#;

    let main_src = r#"
openapi petstore from "petstore.yaml";

use core::schema::validate;

fn main() {
    let pet = petstore::Pet {
        id: 7,
        name: String::from("Mochi"),
    };
    assert(validate(&pet).is_ok());
    let emitted = openapi_json::<petstore::Api>();
    assert(emitted.contains("\"Pet Store\""));
    assert(emitted.contains("\"/pets/{petId}\""));
    println("{} {}", pet.id, pet.name);
}
"#;

    let ws = Workspace::new(&[("src/main.ebe", main_src), ("src/petstore.yaml", spec_v1)]);
    let engine = ws.engine();
    let result = engine.build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let out = std::process::Command::new(exe).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "7 Mochi\n");

    // Verify source origin maps the virtual `petstore` package back to `src/petstore.yaml`
    {
        let mut session = engine.session(ebe_engine::View::Disk);
        let pkgs = session.packages();
        let pet_scope = pkgs
            .env
            .scopes()
            .find(|s| s.path.starts_with("__openapi_petstore_"))
            .expect("imported petstore package exists");
        let pet_pkg_path = pet_scope.path.clone();
        let pet_id = pet_scope.types.get("Pet").copied().expect("imported Pet ADT exists");
        let (syn_text, _) =
            session.text(&format!("src/{pet_pkg_path}/api.ebe")).expect("synthesized text exists");
        let pet_offset = syn_text
            .find("pub schema struct Pet")
            .expect("Pet declaration in synthesized file") as u32;
        let origin = session.openapi_origin(pet_id.file, pet_offset);
        assert!(origin.is_some(), "expected openapi origin mapping for imported Pet");
        let (spec_path, span) = origin.unwrap();
        assert!(spec_path.ends_with("petstore.yaml"), "unexpected path: {}", spec_path.display());
        assert!(span.0 < span.1, "expected non-empty span in petstore.yaml");
    }

    // Verify incremental recheck when `petstore.yaml` adds a new required field
    let spec_v2 = format!("{spec_v1}        species:\n          type: string\n")
        .replace("required: [id, name]", "required: [id, name, species]");
    std::fs::write(ws.root.join("src/petstore.yaml"), spec_v2).unwrap();
    let recheck = engine.build();
    assert!(
        recheck.output.is_none(),
        "expected compile error after petstore.yaml added required field `species`"
    );
    let rendered = render(&ws.root, &recheck);
    assert!(rendered.contains("species"), "{rendered}");
}

#[test]
fn conforms_to_catches_breaking_contract_change() {
    let baseline = r#"{
  "openapi": "3.1.0",
  "info": { "title": "Orders", "version": "1.0.0" },
  "paths": {
    "/orders/{id}": {
      "get": {
        "operationId": "get_order",
        "parameters": [
          { "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }
        ],
        "responses": {
          "200": {
            "description": "ok",
            "content": { "application/json": { "schema": { "type": "string" } } }
          }
        }
      }
    }
  }
}"#;

    let src = r#"
openapi baseline from "baseline.openapi.json";

#[conforms_to("baseline::Api")]
api Orders {
    info { title: "Orders", version: "2.0.0" }
    GET "/orders" as list_orders() -> { 200: String };
}
fn main() {}
"#;

    let ws = Workspace::new(&[("src/main.ebe", src), ("src/baseline.openapi.json", baseline)]);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_none(), "expected breaking change diagnostic from #[conforms_to]");
    let rendered = render(&ws.root, &result);
    assert!(rendered.contains("breaking") || rendered.contains("/orders/{id}"), "{rendered}");
}

#[test]
fn emit_and_diff_openapi_session_apis() {
    let ws = Workspace::single(
        r#"
schema struct Book {
    pub id: i64,
    pub title: String where { min_len: 1 },
}

api Library {
    info { title: "Library", version: "1.0.0" }
    GET "/books" as list_books() -> { 200: Vec<Book> };
}

fn main() {}
"#,
    );
    let engine = ws.engine();
    let mut session = engine.session(ebe_engine::View::Disk);
    let json = session.emit_openapi(Some("Library"), false).expect("emit JSON");
    assert!(json.contains("\"openapi\": \"3.1.0\""));
    assert!(json.contains("\"/books\""));
    let yaml = session.emit_openapi(Some("Library"), true).expect("emit YAML");
    assert!(yaml.contains("openapi: \"3.1.0\"") || yaml.contains("openapi: 3.1.0"), "{yaml}");
    assert!(yaml.contains("/books"), "{yaml}");

    // Write emitted JSON as baseline, then diff against `Library` -> no breaking changes
    let baseline = ws.root.join("baseline.openapi.json");
    std::fs::write(&baseline, &json).unwrap();
    let report = session.diff_openapi(&baseline, "Library").expect("diff");
    assert!(!report.has_breaking(), "unexpected breaking changes: {:?}", report.changes);
}
